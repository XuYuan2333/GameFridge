/*
 * gtpadblock.c — GameToolbox 手柄独占模块（x64 / x86）
 *
 * 只在工具箱面板打开期间（由主进程共享内存 active=1 且心跳新鲜）生效：
 *   把游戏里 XInput 读到的按键 / 扳机 / 摇杆 / 震动键全部清零，并吞掉 XInputGetKeystroke 队列，
 *   但保持 XInputGetCapabilities 原样，让游戏认为手柄仍连接、只是没有任何操作。
 * 面板收起后（active=0 或主进程心跳超时）立即恢复透传，不卸载、不改游戏文件。
 *
 * 通过 MinHook 钩住已加载的 xinput1_4 / 1_3 / 1_2 / 1_1 / 9_1_0 模块：
 *   - XInputGetState（按名导出）
 *   - XInputGetStateEx（xinput1_4.dll 的隐藏序号 100，多数游戏用它轮询）
 *   - XInputGetKeystroke（按名导出）
 * 共享内存布局与 Rust 侧 src/padblock.rs 一致（16 字节）：
 *   0 magic('GPB1') | 4 active | 8 ownerPid | 12 heartbeat(GetTickCount)
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <string.h>
#include "MinHook.h"

#define PADBLOCK_MAGIC 0x47504231u /* 'GPB1' */
#define PADBLOCK_SHM_NAME L"Local\\GameToolboxPadBlock"
#define HEARTBEAT_TIMEOUT_MS 900u
#define XINPUT_ERROR_EMPTY 4306u

typedef struct {
    WORD buttons;
    BYTE left_trigger;
    BYTE right_trigger;
    SHORT thumb_lx;
    SHORT thumb_ly;
    SHORT thumb_rx;
    SHORT thumb_ry;
} XINPUT_GAMEPAD;

typedef struct {
    DWORD packet_number;
    XINPUT_GAMEPAD gamepad;
} XINPUT_STATE;

typedef struct {
    WORD virtual_key;
    WCHAR unicode;
    WORD flags;
    BYTE user_index;
    BYTE hid_code;
} XINPUT_KEYSTROKE;

typedef DWORD(WINAPI *PFN_XInputGetState)(DWORD, XINPUT_STATE *);
typedef DWORD(WINAPI *PFN_XInputGetKeystroke)(DWORD, DWORD, XINPUT_KEYSTROKE *);

typedef struct {
    volatile LONG magic;
    volatile LONG active;
    volatile LONG owner_pid;
    volatile LONG heartbeat;
} PadBlockShm;

static PadBlockShm *g_shm = NULL;
static SRWLOCK g_shm_lock = SRWLOCK_INIT;

static PFN_XInputGetState g_real_get_state = NULL;
static PFN_XInputGetState g_real_get_state_ex = NULL;
static PFN_XInputGetKeystroke g_real_get_keystroke = NULL;

/* ------------------------------------------------------------------ 共享内存 */

static PadBlockShm *get_shm(void) {
    PadBlockShm *s = g_shm;
    if (s != NULL) {
        return s;
    }
    AcquireSRWLockExclusive(&g_shm_lock);
    s = g_shm;
    if (s == NULL) {
        HANDLE h = OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, FALSE, PADBLOCK_SHM_NAME);
        if (h != NULL) {
            s = (PadBlockShm *)MapViewOfFile(h, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, sizeof(PadBlockShm));
            CloseHandle(h);
            g_shm = s;
        }
    }
    ReleaseSRWLockExclusive(&g_shm_lock);
    return s;
}

static int blocking_now(void) {
    PadBlockShm *s = g_shm;
    if (s == NULL) {
        s = get_shm();
        if (s == NULL) {
            return 0;
        }
    }
    if ((DWORD)s->magic != PADBLOCK_MAGIC || s->active == 0) {
        return 0;
    }
    DWORD age = GetTickCount() - (DWORD)s->heartbeat;
    return age <= HEARTBEAT_TIMEOUT_MS;
}

/* ------------------------------------------------------------------ 钩子回调 */

static DWORD WINAPI hook_get_state(DWORD index, XINPUT_STATE *state) {
    if (g_real_get_state == NULL) {
        return ERROR_DEVICE_NOT_CONNECTED;
    }
    DWORD rc = g_real_get_state(index, state);
    if (rc == ERROR_SUCCESS && state != NULL && blocking_now()) {
        ZeroMemory(&state->gamepad, sizeof(state->gamepad));
    }
    return rc;
}

static DWORD WINAPI hook_get_state_ex(DWORD index, XINPUT_STATE *state) {
    if (g_real_get_state_ex == NULL) {
        return ERROR_DEVICE_NOT_CONNECTED;
    }
    DWORD rc = g_real_get_state_ex(index, state);
    if (rc == ERROR_SUCCESS && state != NULL && blocking_now()) {
        ZeroMemory(&state->gamepad, sizeof(state->gamepad));
    }
    return rc;
}

static DWORD WINAPI hook_get_keystroke(DWORD index, DWORD reserved, XINPUT_KEYSTROKE *keystroke) {
    if (g_real_get_keystroke == NULL) {
        return ERROR_DEVICE_NOT_CONNECTED;
    }
    DWORD rc = g_real_get_keystroke(index, reserved, keystroke);
    if (blocking_now()) {
        /* 仍调用原函数把队列排空，避免面板关闭后积压的按键一次性爆发；只把结果丢掉。 */
        if (keystroke != NULL) {
            ZeroMemory(keystroke, sizeof(*keystroke));
        }
        return XINPUT_ERROR_EMPTY;
    }
    return rc;
}

/* ------------------------------------------------------------------ 安装钩子 */

#define MAX_HOOKS 24
#define MAX_XINPUT_MODULES 8

static void *g_hooked_targets[MAX_HOOKS];
static int g_hooked_count = 0;
static HMODULE g_xinput_modules[MAX_XINPUT_MODULES];
static int g_xinput_module_count = 0;

static int target_already_hooked(void *addr) {
    for (int i = 0; i < g_hooked_count; i++) {
        if (g_hooked_targets[i] == addr) {
            return 1;
        }
    }
    return 0;
}

static void install_hook(void *target, void *detour, void **real_slot) {
    if (target == NULL || g_hooked_count >= MAX_HOOKS || target_already_hooked(target)) {
        return;
    }
    LPVOID trampoline = NULL;
    MH_STATUS st = MH_CreateHook(target, detour, &trampoline);
    if (st == MH_OK) {
        g_hooked_targets[g_hooked_count++] = target;
        if (real_slot != NULL && *real_slot == NULL) {
            *real_slot = trampoline;
        }
        /* 先排队，模块扫描完后统一 ApplyQueued：只暂停一次线程，降低首次打开面板时的卡顿。 */
        MH_QueueEnableHook(target);
    } else if (st == MH_ERROR_ALREADY_CREATED) {
        /* 其它组件已挂钩同一函数：不接管原函数，只启用我们自己的钩子会破坏其 trampoline，直接跳过。 */
        g_hooked_targets[g_hooked_count++] = target;
    }
}

static int rva_is_forwarder(DWORD rva, DWORD exp_rva, DWORD exp_size) {
    return rva >= exp_rva && rva < exp_rva + exp_size;
}

static void hook_xinput_module(HMODULE mod) {
    unsigned char *base = (unsigned char *)mod;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)base;
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) {
        return;
    }
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) {
        return;
    }
    DWORD exp_rva = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT].VirtualAddress;
    DWORD exp_size = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT].Size;
    if (exp_rva == 0 || exp_size == 0) {
        return;
    }
    IMAGE_EXPORT_DIRECTORY *exp = (IMAGE_EXPORT_DIRECTORY *)(base + exp_rva);
    DWORD *funcs = (DWORD *)(base + exp->AddressOfFunctions);
    DWORD *names = (DWORD *)(base + exp->AddressOfNames);
    WORD *name_ords = (WORD *)(base + exp->AddressOfNameOrdinals);

    for (DWORD i = 0; i < exp->NumberOfNames; i++) {
        WORD ord = name_ords[i];
        if (ord >= exp->NumberOfFunctions) {
            continue;
        }
        DWORD rva = funcs[ord];
        if (rva == 0 || rva_is_forwarder(rva, exp_rva, exp_size)) {
            continue;
        }
        const char *name = (const char *)(base + names[i]);
        if (strcmp(name, "XInputGetState") == 0) {
            install_hook(base + rva, (void *)hook_get_state, (void **)&g_real_get_state);
        } else if (strcmp(name, "XInputGetKeystroke") == 0) {
            install_hook(base + rva, (void *)hook_get_keystroke, (void **)&g_real_get_keystroke);
        }
    }

    /* xinput1_4.dll 的 XInputGetStateEx 在导出表里没有名字，只有序号 100。 */
    if (exp->Base <= 100) {
        DWORD idx = 100 - exp->Base;
        if (idx < exp->NumberOfFunctions) {
            DWORD rva = funcs[idx];
            if (rva != 0 && !rva_is_forwarder(rva, exp_rva, exp_size)) {
                install_hook(base + rva, (void *)hook_get_state_ex, (void **)&g_real_get_state_ex);
            }
        }
    }
    MH_ApplyQueued();
}

static void scan_xinput_modules(void) {
    static const char *const module_names[] = {
        "xinput1_4.dll",
        "xinput1_3.dll",
        "xinput1_2.dll",
        "xinput1_1.dll",
        "xinput9_1_0.dll",
    };
    for (int i = 0; i < (int)(sizeof(module_names) / sizeof(module_names[0])); i++) {
        HMODULE mod = GetModuleHandleA(module_names[i]);
        if (mod == NULL) {
            continue;
        }
        int seen = 0;
        for (int j = 0; j < g_xinput_module_count; j++) {
            if (g_xinput_modules[j] == mod) {
                seen = 1;
                break;
            }
        }
        if (!seen && g_xinput_module_count < MAX_XINPUT_MODULES) {
            g_xinput_modules[g_xinput_module_count++] = mod;
            hook_xinput_module(mod);
        }
    }
}

static DWORD WINAPI watch_thread(LPVOID param) {
    (void)param;
    /* 等注入线程的 LoadLibraryW 完全返回，避免在加载器锁里挂钩。 */
    Sleep(40);
    if (MH_Initialize() != MH_OK) {
        return 0;
    }
    for (int tick = 0; tick < 130; tick++) {
        scan_xinput_modules();
        /* 前 8 秒快速轮询（等游戏延迟加载 xinput），之后每秒一次检查其它 xinput 版本。 */
        Sleep(tick < 40 ? 200u : 1000u);
    }
    return 0;
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(instance);
        HANDLE thread = CreateThread(NULL, 0, watch_thread, NULL, 0, NULL);
        if (thread != NULL) {
            CloseHandle(thread);
        }
    }
    return TRUE;
}