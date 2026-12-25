/*
 * gtlimiter.c — GameToolbox 内置锁帧引擎（注入到游戏进程里的 Present 钩子）
 *
 * 原理：
 *   1. 在目标进程里创建一个隐藏窗口 + 临时 D3D11 交换链，取出 dxgi.dll 中
 *      IDXGISwapChain / 1 / 2 / 3 / 4 各接口子对象的虚表；
 *   2. 把虚表里的 Present(slot 8) / Present1(slot 22) 换成我们的包装函数
 *      （虚表地址在 dxgi.dll 的只读数据段，VirtualProtect 成可写后修改，对当前
 *       进程私有生效）；
 *   3. 每次 Present 之前，读取共享内存里的目标帧率，按「下一帧时间点」Sleep +
 *      短自旋；游戏跑得比目标帧率低时完全放行，不额外延迟；
 *   4. 如果目标进程加载了 d3d9.dll（老游戏），顺带挂钩 IDirect3DDevice9::Present。
 *
 * 和工具箱（GameToolbox.exe）通过内存映射文件 "Local\GameToolboxLimiter" 通信：
 *   - 工具箱写 targetFps / gamePid / heartbeatMs；
 *   - 钩子写 hookPid / dllReady / dllError / hookedApi / frameCount。
 * 工具箱异常退出时 heartbeat 超过 5 秒不再更新，钩子自动停止限帧。
 *
 * 仅依赖系统 DLL（d3d11 / dxgi / d3d9 / winmm / user32 / gdi32）。
 */
#define WIN32_LEAN_AND_MEAN
#define INITGUID
#include <windows.h>
#include <mmsystem.h>
#include <string.h>
#include <d3d11.h>
#include <d3d9.h>
#include <dxgi1_5.h>

#ifndef STDMETHODCALLTYPE
#define STDMETHODCALLTYPE __stdcall
#endif

/* ------------------------------------------------------------------ 共享内存布局 */

#pragma pack(push, 1)
typedef struct GtlState {
    LONG     magic;        /* 0  'GTLM'                          (工具箱) */
    LONG     targetFps;    /* 4  0 = 不限帧                       (工具箱) */
    LONG     gamePid;      /* 8  工具箱当前要限帧的进程 PID         (工具箱) */
    LONG     heartbeatMs;  /* 12 GetTickCount 低 32 位            (工具箱) */
    LONG     hookPid;      /* 16 本 DLL 所在进程 PID               (DLL) */
    LONG     dllReady;     /* 20 1 = 钩子已装好                    (DLL) */
    LONG     dllError;     /* 24 0 成功 / 1 无共享内存 / 2 建交换链失败 / 3 改虚表失败 / 4 钩子地址异常 (DLL) */
    LONG     hookedApi;    /* 28 bit0 Present, bit1 Present1, bit2 D3D9Present (DLL) */
    LONGLONG frameCount;   /* 32 已提交的帧数（限帧或监控会话期间累加） (DLL) */
    LONG     fpsX10;       /* 40 保留：DLL 侧实时帧率 x10          (DLL) */
    LONG     pad;          /* 44 */
    LONG     frameWrite;          /* 48 帧间隔环形缓冲累计写入次数（uint32 回绕） (DLL) */
    DWORD    frameTimesUs[256];   /* 52 最近 256 帧的呈现间隔（微秒） (DLL) */
} GtlState;
#pragma pack(pop)

#define GTL_MAGIC        0x47544C4Du /* 'GTLM' */
#define GTL_MAP_NAME     L"Local\\GameToolboxLimiter"
#define GTL_HB_TIMEOUT   5000u

#define ERR_SHM      1
#define ERR_SWAPCHAIN 2
#define ERR_VTABLE   3
#define ERR_HOOKADDR 4

/* ------------------------------------------------------------------ 全局状态 */

static GtlState *g_state = NULL;
static DWORD     g_pid = 0;
static LARGE_INTEGER g_qpf;
static LARGE_INTEGER g_qpcBase;
static double    g_nextDeadline = 0.0;
static int       g_lastFps = 0;
static double    g_lastFrameTime = 0.0;

typedef HRESULT (WINAPI *PFN_Present)(void *self, UINT sync, UINT flags);
typedef HRESULT (WINAPI *PFN_Present1)(void *self, UINT sync, UINT flags, const void *params);
typedef HRESULT (WINAPI *PFN_Present9)(void *self, const RECT *src, const RECT *dst, HWND override, const void *dirty);
typedef HRESULT (WINAPI *PFN_QueryInterface)(void *self, const GUID *riid, void **ppv);
typedef ULONG   (WINAPI *PFN_Release)(void *self);

static PFN_Present  g_origPresent = NULL;
static PFN_Present1 g_origPresent1 = NULL;
static PFN_Present9 g_origPresent9 = NULL;

/* ------------------------------------------------------------------ 限帧核心 */

static double NowSeconds(void)
{
    LARGE_INTEGER c;
    QueryPerformanceCounter(&c);
    return (double)(c.QuadPart - g_qpcBase.QuadPart) / (double)g_qpf.QuadPart;
}

/* 记录每一帧的呈现间隔并累加帧数：限帧模式与「仅监控」模式（targetFps 无效）都工作。 */
static void RecordFrame(GtlState *s, double now)
{
    if (g_lastFrameTime > 0.0) {
        double dt = now - g_lastFrameTime;
        /* 挂起/切出后第一帧间隔可能很大，丢弃异常间隔，避免污染 p99 */
        if (dt >= 0.0001 && dt < 1.0) {
            LONG w = s->frameWrite;
            s->frameTimesUs[(DWORD)w & 255u] = (DWORD)(dt * 1000000.0);
            InterlockedExchange(&s->frameWrite, w + 1);
        }
    }
    g_lastFrameTime = now;
    InterlockedIncrement64(&s->frameCount);
}

/* 所有 hook 都在游戏渲染线程上执行：只做 P/Invoke 级操作，不分配内存、不加锁。 */
static void Pace(void)
{
    GtlState *s = g_state;
    if (!s) return;

    if (s->gamePid != (LONG)g_pid) return;
    if (s->hookPid != (LONG)g_pid) return;

    DWORD nowTick = GetTickCount();
    DWORD hb = (DWORD)s->heartbeatMs;
    if ((DWORD)(nowTick - hb) > GTL_HB_TIMEOUT) return;

    double now = NowSeconds();
    LONG fps = s->targetFps;
    if (fps >= 5 && fps <= 1000) {
        if (fps != g_lastFps) { g_lastFps = (int)fps; g_nextDeadline = now; }
        if (g_nextDeadline == 0.0) g_nextDeadline = now;

        double interval = 1.0 / (double)fps;
        if (now - g_nextDeadline > 0.050) g_nextDeadline = now; /* 卡顿/切场景后重新对齐 */
        g_nextDeadline += interval;

        double wait = g_nextDeadline - now;
        if (wait > 0.0025) {
            double ms = (wait - 0.0025) * 1000.0;
            if (ms > 0.5) Sleep((DWORD)ms);
        }

        for (;;) {
            double t = NowSeconds();
            double rem = g_nextDeadline - t;
            if (rem <= 0.0) break;
            if (rem > 0.0004) Sleep(0);
            else YieldProcessor();
        }
        now = NowSeconds();
    } else {
        g_lastFps = 0;
        g_nextDeadline = 0.0;
    }

    RecordFrame(s, now);
}

static HRESULT WINAPI Hooked_Present(void *self, UINT sync, UINT flags)
{
    Pace();
    return g_origPresent(self, sync, flags);
}

static HRESULT WINAPI Hooked_Present1(void *self, UINT sync, UINT flags, const void *params)
{
    Pace();
    return g_origPresent1(self, sync, flags, params);
}

static HRESULT WINAPI Hooked_D3D9Present(void *self, const RECT *src, const RECT *dst, HWND override, const void *dirty)
{
    Pace();
    return g_origPresent9(self, src, dst, override, dirty);
}

/* ------------------------------------------------------------------ 虚表修补 */

static void **VtblOf(void *obj)
{
    return *(void ***)obj;
}

static int AddrInModule(void *addr, const char *dllName)
{
    HMODULE h = NULL;
    char path[MAX_PATH];
    DWORD n;
    const char *base;

    if (!addr) return 0;
    if (!GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                            (LPCSTR)addr, &h) || !h)
        return 0;
    n = GetModuleFileNameA(h, path, MAX_PATH);
    if (!n) return 0;
    base = path;
    for (const char *p = path; *p; ++p) {
        if (*p == '\\' || *p == '/') base = p + 1;
    }
    return _stricmp(base, dllName) == 0;
}

static int PatchSlot(void **slot, void *value, void **outOrig)
{
    DWORD_PTR page = (DWORD_PTR)slot & ~(DWORD_PTR)4095;
    DWORD oldProt = 0, tmp = 0;
    SIZE_T len = (SIZE_T)(((DWORD_PTR)slot + sizeof(void *) - 1) & ~(DWORD_PTR)4095) - page + 4096;

    if (!VirtualProtect((void *)page, len, PAGE_READWRITE, &oldProt)) return 0;
    if (outOrig) *outOrig = *slot;
    *slot = value;
    VirtualProtect((void *)page, len, oldProt, &tmp);
    return 1;
}

/* 给一个交换链对象所实现的所有 DXGI 接口虚表打补丁（每个虚表只改一次）。 */
static int PatchSwapChainObject(void *swapChain)
{
    static const GUID *iids[5] = {
        &IID_IDXGISwapChain, &IID_IDXGISwapChain1, &IID_IDXGISwapChain2,
        &IID_IDXGISwapChain3, &IID_IDXGISwapChain4
    };
    void *seen[5];
    int seenN = 0;
    int mask = 0;

    for (int i = 0; i < 5; i++) {
        void *iface = NULL;
        PFN_QueryInterface qi = (PFN_QueryInterface)VtblOf(swapChain)[0];
        int dup = 0;

        if (FAILED(qi(swapChain, iids[i], &iface)) || !iface) continue;

        void **vt = VtblOf(iface);
        for (int j = 0; j < seenN; j++) {
            if (seen[j] == (void *)vt) { dup = 1; break; }
        }
        if (!dup && seenN < 5) {
            seen[seenN++] = (void *)vt;
            if (AddrInModule(vt[8], "dxgi.dll")) {
                void *orig = NULL;
                if (PatchSlot((void **)&vt[8], (void *)&Hooked_Present, &orig)) {
                    if (!g_origPresent) g_origPresent = (PFN_Present)orig;
                    mask |= 1;
                }
            }
            /* 只有 IDXGISwapChain1 及以上版本的虚表才有 Present1（slot 22）。
               IDXGISwapChain 基础虚表只有 21 个槽位，绝不能写 22，否则踩坏 RTTI。 */
            if (i >= 1 && AddrInModule(vt[22], "dxgi.dll")) {
                void *orig = NULL;
                if (PatchSlot((void **)&vt[22], (void *)&Hooked_Present1, &orig)) {
                    if (!g_origPresent1) g_origPresent1 = (PFN_Present1)orig;
                    mask |= 2;
                }
            }
        }
        ((PFN_Release)vt[2])(iface);
    }
    return mask;
}

/* ------------------------------------------------------------------ 钩子安装 */

static HWND MakeHiddenWindow(HINSTANCE hInst)
{
    WNDCLASSEXW wc;
    ZeroMemory(&wc, sizeof(wc));
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = hInst;
    wc.lpszClassName = L"GameToolboxLimiterHiddenWnd";
    RegisterClassExW(&wc); /* 已注册过会失败，忽略 */
    return CreateWindowExW(0, wc.lpszClassName, L"", WS_POPUP, 0, 0, 1, 1, NULL, NULL, hInst, NULL);
}

static int HookDXGI(HINSTANCE hInst, HWND hwnd)
{
    DXGI_SWAP_CHAIN_DESC sd;
    D3D_FEATURE_LEVEL req = D3D_FEATURE_LEVEL_11_0;
    D3D_FEATURE_LEVEL got = D3D_FEATURE_LEVEL_11_0;
    IDXGISwapChain *sc = NULL;
    ID3D11Device *dev = NULL;
    ID3D11DeviceContext *ctx = NULL;
    HRESULT hr;
    int mask = 0;

    ZeroMemory(&sd, sizeof(sd));
    sd.BufferDesc.Width = 8;
    sd.BufferDesc.Height = 8;
    sd.BufferDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = 1;
    sd.OutputWindow = hwnd;
    sd.Windowed = TRUE;
    sd.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;

    hr = D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, &req, 1,
                                       D3D11_SDK_VERSION, &sd, &sc, &dev, &got, &ctx);
    if (FAILED(hr) || !sc) {
        if (ctx) { ctx->lpVtbl->Release(ctx); ctx = NULL; }
        if (dev) { dev->lpVtbl->Release(dev); dev = NULL; }
        if (sc) { sc->lpVtbl->Release(sc); sc = NULL; }
        hr = D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_WARP, NULL, 0, &req, 1,
                                           D3D11_SDK_VERSION, &sd, &sc, &dev, &got, &ctx);
    }

    if (SUCCEEDED(hr) && sc) {
        mask = PatchSwapChainObject(sc);
    }

    if (ctx) ctx->lpVtbl->Release(ctx);
    if (dev) dev->lpVtbl->Release(dev);
    if (sc) sc->lpVtbl->Release(sc);
    return mask;
}

static int HookD3D9(HINSTANCE hInst, HWND hwnd)
{
    HMODULE h9;
    void *d3d = NULL;
    void *dev9 = NULL;
    D3DPRESENT_PARAMETERS pp;
    HRESULT hr;
    typedef void *(WINAPI *PFN_D3D9Create)(UINT);
    typedef HRESULT (WINAPI *PFN_CreateDevice)(void *self, UINT adapter, D3DDEVTYPE type, HWND wnd,
                                               DWORD flags, D3DPRESENT_PARAMETERS *params, void **device);
    int mask = 0;

    if (!GetModuleHandleW(L"d3d9.dll")) return 0; /* 目标进程没用到 D3D9 就不碰 */
    h9 = LoadLibraryW(L"d3d9.dll");
    if (!h9) return 0;

    PFN_D3D9Create pCreate = (PFN_D3D9Create)GetProcAddress(h9, "Direct3DCreate9");
    if (!pCreate) return 0;
    d3d = pCreate(D3D_SDK_VERSION);
    if (!d3d) return 0;

    ZeroMemory(&pp, sizeof(pp));
    pp.BackBufferWidth = 8;
    pp.BackBufferHeight = 8;
    pp.BackBufferCount = 1;
    pp.BackBufferFormat = D3DFMT_UNKNOWN;
    pp.hDeviceWindow = hwnd;
    pp.Windowed = TRUE;
    pp.SwapEffect = D3DSWAPEFFECT_DISCARD;

    hr = ((PFN_CreateDevice)VtblOf(d3d)[16])(d3d, D3DADAPTER_DEFAULT, D3DDEVTYPE_HAL, hwnd,
                                             D3DCREATE_SOFTWARE_VERTEXPROCESSING, &pp, &dev9);
    if (SUCCEEDED(hr) && dev9) {
        void **vt = VtblOf(dev9);
        if (AddrInModule(vt[17], "d3d9.dll")) {
            void *orig = NULL;
            if (PatchSlot((void **)&vt[17], (void *)&Hooked_D3D9Present, &orig)) {
                g_origPresent9 = (PFN_Present9)orig;
                mask |= 4;
            }
        }
        ((PFN_Release)vt[2])(dev9);
    }
    ((PFN_Release)VtblOf(d3d)[2])(d3d);
    return mask;
}

/* ------------------------------------------------------------------ 初始化线程 */

static DWORD WINAPI InitThread(LPVOID param)
{
    HINSTANCE hInst = (HINSTANCE)param;
    HANDLE hMap;
    HWND hwnd;
    int mask;

    g_pid = GetCurrentProcessId();
    QueryPerformanceFrequency(&g_qpf);
    QueryPerformanceCounter(&g_qpcBase);

    hMap = OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, FALSE, GTL_MAP_NAME);
    if (!hMap) return 0;
    g_state = (GtlState *)MapViewOfFile(hMap, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, sizeof(GtlState));
    CloseHandle(hMap);
    if (!g_state) return 0;
    if (g_state->magic != GTL_MAGIC) { g_state = NULL; return 0; }

    InterlockedExchange(&g_state->hookPid, (LONG)g_pid);
    InterlockedExchange(&g_state->dllError, 0);

    /* 抬高本进程定时器精度（Sleep 1ms 粒度），降低 Sleep 偏差。 */
    timeBeginPeriod(1);

    hwnd = MakeHiddenWindow(hInst);
    if (!hwnd) {
        InterlockedExchange(&g_state->dllError, ERR_SWAPCHAIN);
        return 0;
    }

    mask = HookDXGI(hInst, hwnd);
    mask |= HookD3D9(hInst, hwnd);

    DestroyWindow(hwnd);

    if (mask == 0) {
        /* 区分「交换链没建起来」和「建起来了但没找到 dxgi 的虚表」 */
        InterlockedExchange(&g_state->dllError, ERR_HOOKADDR);
        return 0;
    }

    InterlockedExchange(&g_state->hookedApi, mask);
    InterlockedExchange(&g_state->dllReady, 1);
    return 0;
}

BOOL WINAPI DllMain(HINSTANCE hInst, DWORD reason, LPVOID reserved)
{
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(hInst);
        /* DllMain 里不能做重活（加载器锁），起一个线程去装钩子 */
        HANDLE t = CreateThread(NULL, 0, InitThread, (LPVOID)hInst, 0, NULL);
        if (t) CloseHandle(t);
    }
    return TRUE;
}