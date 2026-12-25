using System.Runtime.InteropServices;

namespace GameToolbox.Limiter;

/// <summary>
/// 与注入到游戏里的 gtlimiter DLL 之间的共享内存（内存映射文件 "Local\GameToolboxLimiter"）。
/// 布局必须与 Native/gtlimiter.c 的 GtlState 一致（pack=1）：
///   0 magic(4) | 4 targetFps | 8 gamePid | 12 heartbeatMs | 16 hookPid | 20 dllReady |
///   24 dllError | 28 hookedApi | 32 frameCount(8) | 40 fpsX10 | 44 pad
/// </summary>
internal sealed class LimiterSharedMemory : IDisposable
{
    public const string MapName = @"Local\GameToolboxLimiter";
    public const int Magic = 0x47544C4D; // 'GTLM'
    private const int Size = 4096;

    public const int OffMagic = 0;
    public const int OffTargetFps = 4;
    public const int OffGamePid = 8;
    public const int OffHeartbeatMs = 12;
    public const int OffHookPid = 16;
    public const int OffDllReady = 20;
    public const int OffDllError = 24;
    public const int OffHookedApi = 28;
    public const int OffFrameCount = 32;
    public const int OffFpsX10 = 40;

    private IntPtr _mapping = IntPtr.Zero;
    private IntPtr _ptr = IntPtr.Zero;

    public bool IsOpen => _ptr != IntPtr.Zero;

    public bool OpenOrCreate()
    {
        if (_ptr != IntPtr.Zero) return true;
        try
        {
            IntPtr h = LimiterNative.CreateFileMappingW(LimiterNative.INVALID_HANDLE_VALUE, IntPtr.Zero,
                LimiterNative.PAGE_READWRITE, 0, Size, MapName);
            if (h == IntPtr.Zero) return false;
            IntPtr p = LimiterNative.MapViewOfFile(h, 0x0006 /* FILE_MAP_READ|FILE_MAP_WRITE */, 0, 0, new UIntPtr(Size));
            if (p == IntPtr.Zero)
            {
                LimiterNative.CloseHandle(h);
                return false;
            }
            _mapping = h;
            _ptr = p;
            if (ReadInt(OffMagic) != Magic) WriteInt(OffMagic, Magic);
            return true;
        }
        catch { return false; }
    }

    public int TargetFps => ReadInt(OffTargetFps);
    public int GamePid => ReadInt(OffGamePid);
    public int HookPid => ReadInt(OffHookPid);
    public int DllReady => ReadInt(OffDllReady);
    public int DllError => ReadInt(OffDllError);
    public int HookedApi => ReadInt(OffHookedApi);
    public long FrameCount => ReadLong(OffFrameCount);

    public void WriteInt(int offset, int value)
    {
        if (_ptr != IntPtr.Zero) Marshal.WriteInt32(_ptr, offset, value);
    }

    public void WriteLong(int offset, long value)
    {
        if (_ptr != IntPtr.Zero) Marshal.WriteInt64(_ptr, offset, value);
    }

    public int ReadInt(int offset)
    {
        return _ptr == IntPtr.Zero ? 0 : Marshal.ReadInt32(_ptr, offset);
    }

    public long ReadLong(int offset)
    {
        return _ptr == IntPtr.Zero ? 0 : Marshal.ReadInt64(_ptr, offset);
    }

    /// <summary>开始一次新的会话时复位 DLL 状态位（hookPid/dllReady/dllError/hookedApi）。</summary>
    public void ResetHookState()
    {
        WriteInt(OffHookPid, 0);
        WriteInt(OffDllReady, 0);
        WriteInt(OffDllError, 0);
        WriteInt(OffHookedApi, 0);
    }

    public void WriteSession(int gamePid, int targetFps)
    {
        WriteLong(OffFrameCount, 0);
        WriteInt(OffGamePid, gamePid);
        WriteInt(OffTargetFps, targetFps);
        TouchHeartbeat();
    }

    public void TouchHeartbeat()
    {
        WriteInt(OffHeartbeatMs, Environment.TickCount);
    }

    public void SetTargetFps(int fps) => WriteInt(OffTargetFps, fps);

    public void Dispose()
    {
        try { if (_ptr != IntPtr.Zero) LimiterNative.UnmapViewOfFile(_ptr); } catch { }
        try { if (_mapping != IntPtr.Zero) LimiterNative.CloseHandle(_mapping); } catch { }
        _ptr = IntPtr.Zero;
        _mapping = IntPtr.Zero;
    }
}