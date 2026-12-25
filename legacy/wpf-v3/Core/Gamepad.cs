using System.Runtime.InteropServices;

namespace GameToolbox;

internal enum PadAction { Up, Down, Left, Right, A, B, X, Y, Start, Back, LB, RB }

internal struct PadState
{
    public ushort Buttons;
    public short LeftX;
    public short LeftY;
}

/// <summary>XInput 读取（xinput1_4.dll，Win8+ 自带；失败回退 xinput9_1_0.dll）。</summary>
internal static class XInput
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

    public static bool TryReadAny(out PadState state)
    {
        for (int i = 0; i < 4; i++)
        {
            if (TryRead(i, out state)) return true;
        }
        state = default;
        return false;
    }

    private static bool TryRead(int index, out PadState pad)
    {
        if (_api == 3) { pad = default; return false; }

        if (_api == 0 || _api == 1)
        {
            try
            {
                if (XInputGetState14(index, out XINPUT_STATE s) == 0)
                {
                    _api = 1;
                    pad = ToPad(s);
                    return true;
                }
                if (_api == 0) _api = 1;
                pad = default;
                return false;
            }
            catch (DllNotFoundException) { _api = 2; }
            catch (EntryPointNotFoundException) { _api = 2; }
        }

        if (_api == 2)
        {
            try
            {
                if (XInputGetState910(index, out XINPUT_STATE s) == 0)
                {
                    pad = ToPad(s);
                    return true;
                }
                pad = default;
                return false;
            }
            catch (DllNotFoundException) { _api = 3; }
            catch (EntryPointNotFoundException) { _api = 3; }
        }

        pad = default;
        return false;
    }

    private static PadState ToPad(XINPUT_STATE s)
    {
        return new PadState
        {
            Buttons = s.Gamepad.wButtons,
            LeftX = s.Gamepad.sThumbLX,
            LeftY = s.Gamepad.sThumbLY
        };
    }
}