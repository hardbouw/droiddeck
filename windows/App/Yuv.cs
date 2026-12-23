namespace DroidDeckApp;

/// NV12 (what Windows' video decoder gives) to 32-bit BGR.
static class Yuv
{
    /// `stride` is the source's bytes per row and `planeHeight` its rows of luma
    /// (the decoder rounds both up); only width × height pixels are converted.
    public static unsafe void ToBgr(byte* src, int stride, int planeHeight, int width, int height, bool bt601, bool fullRange, byte[] dst)
    {
        // 16.16 fixed point.
        int yMul = fullRange ? 65536 : 76309, yOff = fullRange ? 0 : 16;
        double range = fullRange ? 1 : 255.0 / 224;
        double kr = bt601 ? 0.299 : 0.2126, kb = bt601 ? 0.114 : 0.0722, kg = 1 - kr - kb;
        int rv = (int)(2 * (1 - kr) * range * 65536), bu = (int)(2 * (1 - kb) * range * 65536);
        int gu = (int)(2 * (1 - kb) * kb / kg * range * 65536), gv = (int)(2 * (1 - kr) * kr / kg * range * 65536);
        nint s = (nint)src;
        Parallel.For(0, (height + 1) / 2, pair =>
        {
            fixed (byte* d0 = dst)
            {
                byte* uv = (byte*)s + (long)stride * planeHeight + (long)stride * pair;
                for (int row = pair * 2; row < Math.Min(pair * 2 + 2, height); row++)
                {
                    byte* y = (byte*)s + (long)stride * row;
                    uint* d = (uint*)(d0 + (long)width * 4 * row);
                    for (int x = 0; x < width; x++)
                    {
                        int c = (y[x] - yOff) * yMul + 32768;
                        int u = uv[x & ~1] - 128, v = uv[x | 1] - 128;
                        int r = (c + rv * v) >> 16, g = (c - gu * u - gv * v) >> 16, b = (c + bu * u) >> 16;
                        d[x] = 0xFF000000u | (uint)Clamp(r) << 16 | (uint)Clamp(g) << 8 | (uint)Clamp(b);
                    }
                }
            }
        });
    }

    static int Clamp(int v) => v < 0 ? 0 : v > 255 ? 255 : v;
}
