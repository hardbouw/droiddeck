using System.Runtime.InteropServices;

namespace DroidDeckApp;

/// A decoded picture, 32-bit BGR without padding.
sealed class Frame
{
    public int Width, Height;
    public byte[] Pixels = [];
}

/// Windows' own H.264 decoder. One thread at a time.
sealed unsafe class H264Decoder : MfObject
{
    const int NeedMoreInput = unchecked((int)0xC00D6D72), StreamChange = unchecked((int)0xC00D6D61), NotAccepting = unchecked((int)0xC00D36B5);

    readonly int width, height;
    int stride, planeHeight, outputSize;
    bool bt601, fullRange;

    [StructLayout(LayoutKind.Sequential)] struct OutputInfo { public uint Flags, Size, Alignment; }
    [StructLayout(LayoutKind.Sequential)] struct OutputBuffer { public uint Stream; public nint Sample; public uint Status; public nint Events; }

    static nint Create() { Mf.Start(); return Mf.CreateDecoder(); }

    /// `width` × `height` is the picture the phone sends; the decoder may add rows below it.
    public H264Decoder(uint width, uint height) : base(Create())
    {
        this.width = (int)width;
        this.height = (int)height;
        nint a;
        if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)T[8])(P, &a) >= 0)
            using (var attributes = new MfObject(a)) attributes.Set(Mf.LowLatency, 1u); // every picture at once, not a few frames later
        using var input = Mf.VideoType(Mf.H264, width, height);
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, uint, nint, uint, int>)T[15])(P, 0, input.P, 0));
        ChooseOutput();
        Message(0x10000000); // begin streaming
        Message(0x10000003); // start of stream
    }

    void Message(uint m) => ((delegate* unmanaged[Stdcall]<nint, uint, nint, int>)T[23])(P, m, 0);

    void ChooseOutput()
    {
        for (uint i = 0; ; i++)
        {
            nint t;
            Mf.Check(((delegate* unmanaged[Stdcall]<nint, uint, uint, nint*, int>)T[14])(P, 0, i, &t));
            using var type = new MfObject(t);
            if (type.Id(Mf.Subtype) != Mf.Nv12) continue;
            Mf.Check(((delegate* unmanaged[Stdcall]<nint, uint, nint, uint, int>)T[16])(P, 0, t, 0));
            var size = type.U64(Mf.FrameSize) ?? 0;
            stride = (int)(type.U32(Mf.Stride) ?? (uint)(size >> 32));
            planeHeight = (int)(uint)size;
            bt601 = type.U32(Mf.Matrix) is { } m ? m == 2 : height < 720 && width < 720;
            fullRange = type.U32(Mf.Range) == 1;
            OutputInfo info;
            Mf.Check(((delegate* unmanaged[Stdcall]<nint, uint, OutputInfo*, int>)T[7])(P, 0, &info));
            outputSize = Math.Max((int)info.Size, stride * planeHeight * 3 / 2);
            return;
        }
    }

    /// Feed one access unit; `show` gets the newest picture, when there is one.
    public void Decode(byte[] data, long time, Frame into, Action show)
    {
        using var s = MfSample.From(data, time);
        bool got = false;
        var hr = Input(s);
        if (hr == NotAccepting) { got |= Drain(into); hr = Input(s); }
        Mf.Check(hr);
        got |= Drain(into);
        if (got) show();
    }

    int Input(MfSample s) => ((delegate* unmanaged[Stdcall]<nint, uint, nint, uint, int>)T[24])(P, 0, s.P, 0);

    bool Drain(Frame into)
    {
        bool got = false;
        while (true)
        {
            using var s = MfSample.Create(outputSize);
            var o = new OutputBuffer { Sample = s.P };
            uint status;
            var hr = ((delegate* unmanaged[Stdcall]<nint, uint, uint, OutputBuffer*, uint*, int>)T[25])(P, 0, 1, &o, &status);
            if (o.Events != 0) Marshal.Release(o.Events);
            if (hr == NeedMoreInput) return got;
            if (hr == StreamChange) { ChooseOutput(); continue; }
            Mf.Check(hr);
            s.WithBytes((p, n) =>
            {
                int w = Math.Min(width, stride), h = Math.Min(height, planeHeight);
                if (n < stride * planeHeight * 3 / 2) return -1;
                lock (into)
                {
                    if (into.Pixels.Length != w * h * 4) into.Pixels = new byte[w * h * 4];
                    into.Width = w;
                    into.Height = h;
                    Yuv.ToBgr((byte*)p, stride, planeHeight, w, h, bt601, fullRange, into.Pixels);
                }
                got = true;
                return -1;
            });
        }
    }
}

/// Saves the phone's H.264 stream as an .mp4 without encoding it again.
sealed unsafe class Mp4Recorder : MfObject
{
    readonly uint stream;
    long first = -1;
    (byte[] Data, long Time, bool Key)? held; // written when the next one tells how long it was shown

    static nint Create(string path) { Mf.Start(); return Mf.CreateWriter(path); }

    public Mp4Recorder(string path, uint width, uint height, byte[] parameterSets) : base(Create(path))
    {
        using var type = Mf.VideoType(Mf.H264, width, height);
        type.Set(Mf.BitRate, 8_000_000u);
        type.Set(Mf.SequenceHeader, parameterSets);
        uint s;
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, nint, uint*, int>)T[3])(P, type.P, &s));
        stream = s;
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, uint, nint, nint, int>)T[4])(P, s, type.P, 0));
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, int>)T[5])(P));
    }

    public bool Started => first >= 0;

    /// Begin with the picture on the screen now: `since` is everything from the last key frame,
    /// squeezed into the moment before `now`. (On a still screen the next key frame may be long in coming.)
    public void Begin(IReadOnlyList<(byte[] Data, bool Key)> since, long now)
    {
        for (int i = 0; i < since.Count; i++) Add(since[i].Data, now - (since.Count - i) * 1000L, since[i].Key);
    }

    /// `time` in 100-nanosecond steps. Nothing is kept before the first key frame.
    public void Add(byte[] data, long time, bool key)
    {
        if (first < 0)
        {
            if (!key) return;
            first = time;
        }
        if (held is { } h) Write(h.Data, h.Time, Math.Max(time - h.Time, 1), h.Key);
        held = (data, time, key);
    }

    void Write(byte[] data, long time, long length, bool key)
    {
        using var s = MfSample.From(data, time - first);
        s.Length = length;
        if (key) s.Set(Mf.CleanPoint, 1u);
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, uint, nint, int>)T[6])(P, stream, s.P));
    }

    /// `end`: when recording stopped, on the stream's clock (a still screen sends nothing).
    public void Finish(long end)
    {
        if (held is { } h) Write(h.Data, h.Time, Math.Clamp(end - h.Time, 333_333, 36_000_000_000), h.Key);
        held = null;
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, int>)T[11])(P));
    }
}
