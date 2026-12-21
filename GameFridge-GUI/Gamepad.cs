using System;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace GameFridge;

internal enum PadButton
{
    Up, Down, Left, Right, A, B, X, Y, Start, Back
}

/// <summary>
/// XInput 手柄轮询：只负责把"摇杆 / 十字键 / 按键"翻成离散事件，不依赖任何驱动。
/// 通过 xinput1_4.dll（Win8+ 自带）读取，失败时回退 xinput9_1_0.dll。
/// </summary>
internal sealed class GamepadPoller : IDisposable
{
    [StructLayout(LayoutKind.Sequential)]
    private struct XINPUT_GAMEPAD
    {
        public ushort wButtons;
        public byte bLeftTrigger;
        public byte bRightTrigger;
        public short sThumbLX;
        public short sThumbLY;
        public short sThumbRX;
        public short sThumbRY;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct XINPUT_STATE
    {
        public uint dwPacketNumber;
        public XINPUT_GAMEPAD Gamepad;
    }

    [DllImport("xinput1_4.dll", EntryPoint = "XInputGetState")]
    private static extern int XInputGetState14(int dwUserIndex, out XINPUT_STATE state);

    [DllImport("xinput9_1_0.dll", EntryPoint = "XInputGetState")]
    private static extern int XInputGetState910(int dwUserIndex, out XINPUT_STATE state);

    // 0=未知 1=xinput1_4 2=xinput9_1_0 3=都不可用
    private static int _api;

    private const ushort BTN_DPAD_UP = 0x0001;
    private const ushort BTN_DPAD_DOWN = 0x0002;
    private const ushort BTN_DPAD_LEFT = 0x0004;
    private const ushort BTN_DPAD_RIGHT = 0x0008;
    private const ushort BTN_START = 0x0010;
    private const ushort BTN_BACK = 0x0020;
    private const ushort BTN_A = 0x1000;
    private const ushort BTN_B = 0x2000;
    private const ushort BTN_X = 0x4000;
    private const ushort BTN_Y = 0x8000;

    private readonly System.Windows.Forms.Timer _timer = new System.Windows.Forms.Timer();
    private ushort _prevButtons;
    private int _heldDir;
    private DateTime _nextRepeat = DateTime.MinValue;

    public bool Active { get; set; }
    public event Action<PadButton>? Pressed;

    public GamepadPoller()
    {
        _timer.Interval = 60;
        _timer.Tick += (_, __) => Poll();
        _timer.Start();
    }

    private static bool TryGetState(int index, out XINPUT_STATE state)
    {
        if (_api == 3) { state = default; return false; }

        if (_api == 0 || _api == 1)
        {
            try
            {
                if (XInputGetState14(index, out state) == 0) { _api = 1; return true; }
                if (_api == 0) { _api = 1; }
                return false;
            }
            catch (DllNotFoundException) { _api = 2; }
            catch (EntryPointNotFoundException) { _api = 2; }
        }

        if (_api == 2)
        {
            try
            {
                if (XInputGetState910(index, out state) == 0) return true;
                return false;
            }
            catch (DllNotFoundException) { _api = 3; }
            catch (EntryPointNotFoundException) { _api = 3; }
        }

        state = default;
        return false;
    }

    private void Poll()
    {
        if (!Active)
        {
            _prevButtons = 0;
            _heldDir = 0;
            return;
        }

        XINPUT_STATE st = default;
        bool ok = false;
        for (int i = 0; i < 4 && !ok; i++) ok = TryGetState(i, out st);
        if (!ok)
        {
            _prevButtons = 0;
            _heldDir = 0;
            return;
        }

        ushort buttons = st.Gamepad.wButtons;
        ushort pressed = (ushort)(buttons & ~_prevButtons);

        if ((pressed & BTN_A) != 0) Raise(PadButton.A);
        if ((pressed & BTN_B) != 0) Raise(PadButton.B);
        if ((pressed & BTN_X) != 0) Raise(PadButton.X);
        if ((pressed & BTN_Y) != 0) Raise(PadButton.Y);
        if ((pressed & BTN_START) != 0) Raise(PadButton.Start);
        if ((pressed & BTN_BACK) != 0) Raise(PadButton.Back);

        int dir = 0;
        if ((buttons & BTN_DPAD_UP) != 0 || st.Gamepad.sThumbLY > 18000) dir = 1;
        else if ((buttons & BTN_DPAD_DOWN) != 0 || st.Gamepad.sThumbLY < -18000) dir = 2;
        else if ((buttons & BTN_DPAD_LEFT) != 0 || st.Gamepad.sThumbLX < -18000) dir = 3;
        else if ((buttons & BTN_DPAD_RIGHT) != 0 || st.Gamepad.sThumbLX > 18000) dir = 4;

        DateTime now = DateTime.UtcNow;
        if (dir != 0)
        {
            bool fire = false;
            if (dir != _heldDir)
            {
                _heldDir = dir;
                _nextRepeat = now.AddMilliseconds(420);
                fire = true;
            }
            else if (now >= _nextRepeat)
            {
                _nextRepeat = now.AddMilliseconds(130);
                fire = true;
            }
            if (fire) Raise(dir == 1 ? PadButton.Up : dir == 2 ? PadButton.Down : dir == 3 ? PadButton.Left : PadButton.Right);
        }
        else
        {
            _heldDir = 0;
        }

        _prevButtons = buttons;
    }

    private void Raise(PadButton b)
    {
        var handler = Pressed;
        if (handler != null) handler(b);
    }

    public void Dispose()
    {
        try { _timer.Stop(); _timer.Dispose(); } catch { }
    }
}