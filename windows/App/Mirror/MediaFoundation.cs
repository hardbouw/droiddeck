using System.Runtime.InteropServices;

namespace DroidDeckApp;

/// The few Media Foundation calls DroidDeck needs, made straight through the COM tables.
/// Every wrapper owns one reference and frees it in Dispose.
unsafe class MfObject(nint p) : IDisposable
{
    public nint P { get; private set; } = p;
    protected void** T => *(void***)P;
    public void Dispose()
    {
        if (P == 0) return;
        Marshal.Release(P);
        P = 0;
        GC.SuppressFinalize(this);
    }
    ~MfObject() { if (P != 0) Marshal.Release(P); }

    // IMFAttributes: slots 3 to 32, shared by media types and samples.
    public void Set(Guid key, uint v) => Mf.Check(((delegate* unmanaged[Stdcall]<nint, Guid*, uint, int>)T[21])(P, &key, v));
    public void Set(Guid key, ulong v) => Mf.Check(((delegate* unmanaged[Stdcall]<nint, Guid*, ulong, int>)T[22])(P, &key, v));
    public void Set(Guid key, Guid v) => Mf.Check(((delegate* unmanaged[Stdcall]<nint, Guid*, Guid*, int>)T[24])(P, &key, &v));
    public void Set(Guid key, byte[] v) { fixed (byte* b = v) Mf.Check(((delegate* unmanaged[Stdcall]<nint, Guid*, byte*, uint, int>)T[26])(P, &key, b, (uint)v.Length)); }
    public uint? U32(Guid key) { uint v; return ((delegate* unmanaged[Stdcall]<nint, Guid*, uint*, int>)T[7])(P, &key, &v) >= 0 ? v : null; }
    public ulong? U64(Guid key) { ulong v; return ((delegate* unmanaged[Stdcall]<nint, Guid*, ulong*, int>)T[8])(P, &key, &v) >= 0 ? v : null; }
    public Guid? Id(Guid key) { Guid v; return ((delegate* unmanaged[Stdcall]<nint, Guid*, Guid*, int>)T[10])(P, &key, &v) >= 0 ? v : null; }
}

sealed unsafe class MfSample(nint p) : MfObject(p)
{
    public static MfSample Create(int size)
    {
        nint s, b;
        Mf.Check(Mf.MFCreateSample(&s));
        var sample = new MfSample(s);
        Mf.Check(Mf.MFCreateMemoryBuffer((uint)size, &b));
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, nint, int>)sample.T[42])(s, b));
        Marshal.Release(b);
        return sample;
    }

    public static MfSample From(byte[] data, long time)
    {
        var s = Create(data.Length);
        s.WithBytes((dst, _) => { Marshal.Copy(data, 0, dst, data.Length); return data.Length; });
        s.Time = time;
        return s;
    }

    /// In 100-nanosecond steps.
    public long Time { set => Mf.Check(((delegate* unmanaged[Stdcall]<nint, long, int>)T[36])(P, value)); }
    public long Length { set => Mf.Check(((delegate* unmanaged[Stdcall]<nint, long, int>)T[38])(P, value)); }

    /// Run `f` on the sample's bytes and how many there are; a result of 0 or more becomes the new length.
    public void WithBytes(Func<nint, int, int> f)
    {
        nint b;
        Mf.Check(((delegate* unmanaged[Stdcall]<nint, nint*, int>)T[41])(P, &b));
        var bt = *(void***)b;
        try
        {
            byte* data; uint max, cur;
            Mf.Check(((delegate* unmanaged[Stdcall]<nint, byte**, uint*, uint*, int>)bt[3])(b, &data, &max, &cur));
            int n;
            try { n = f((nint)data, (int)cur); }
            finally { ((delegate* unmanaged[Stdcall]<nint, int>)bt[4])(b); }
            if (n >= 0) Mf.Check(((delegate* unmanaged[Stdcall]<nint, uint, int>)bt[6])(b, (uint)n));
        }
        finally { Marshal.Release(b); }
    }
}

static unsafe partial class Mf
{
    [LibraryImport("mfplat.dll")] private static partial int MFStartup(uint version, uint flags);
    [LibraryImport("mfplat.dll")] internal static partial int MFCreateSample(nint* s);
    [LibraryImport("mfplat.dll")] internal static partial int MFCreateMemoryBuffer(uint size, nint* b);
    [LibraryImport("mfplat.dll")] private static partial int MFCreateMediaType(nint* t);
    [LibraryImport("mfreadwrite.dll", StringMarshalling = StringMarshalling.Utf16)] private static partial int MFCreateSinkWriterFromURL(string url, nint stream, nint attributes, nint* w);
    [LibraryImport("ole32.dll")] private static partial int CoCreateInstance(Guid* c, nint outer, uint ctx, Guid* iid, nint* o);
    [LibraryImport("ole32.dll")] private static partial int CoInitializeEx(nint r, uint flags);

    public static readonly Guid MajorType = new("48eba18e-f8c9-4687-bf11-0a74c9f96a8f"), Subtype = new("f7e34c9a-42e8-4714-b74b-cb29d72c35e5"),
        FrameSize = new("1652c33d-d6b2-4012-b834-72030849a37d"), FrameRate = new("c459a2e8-3d2c-4e44-b132-fee5156c7bb0"),
        PixelAspect = new("c6376a1e-8d0a-4027-be45-6d9a0ad39bb6"), Interlace = new("e2724bb8-e676-4806-b4b2-a8d6efb44ccd"),
        BitRate = new("20332624-fb0d-4d9e-bd0d-cbf6786c102e"), Stride = new("644b4e48-1e02-4516-b0eb-c01ca9d49ac6"),
        Matrix = new("3e23d450-2c75-4d25-a00e-b91670d12327"), Range = new("c21b8ee5-b956-4071-8daf-325edf5cab11"),
        SequenceHeader = new("3c036de7-3ad0-4c9e-9216-ee6d6ac21cb3"), CleanPoint = new("9cdf01d8-a0f0-43ba-b077-eaa06cbd728d"),
        LowLatency = new("9c27891a-ed7a-40e1-88e8-b22727a024ee"),
        Video = new("73646976-0000-0010-8000-00AA00389B71"), H264 = new("34363248-0000-0010-8000-00AA00389B71"), Nv12 = new("3231564E-0000-0010-8000-00AA00389B71");

    static readonly Guid DecoderClass = new("62CE7E72-4C71-4d20-B15D-452831A87D9D"), TransformId = new("bf94c121-5b05-4e6f-8000-ba598961414d");

    public static void Check(int hr) { if (hr < 0) Marshal.ThrowExceptionForHR(hr); }

    static bool started;
    public static void Start()
    {
        CoInitializeEx(0, 0); // this thread; an error only means it was done already
        if (started) return;
        Check(MFStartup(0x20070, 0));
        started = true;
    }

    public static ulong Pack(uint hi, uint lo) => (ulong)hi << 32 | lo;

    public static MfObject VideoType(Guid subtype, uint width, uint height)
    {
        nint t;
        Check(MFCreateMediaType(&t));
        var o = new MfObject(t);
        o.Set(MajorType, Video);
        o.Set(Subtype, subtype);
        o.Set(FrameSize, Pack(width, height));
        o.Set(FrameRate, Pack(60, 1));
        o.Set(PixelAspect, Pack(1, 1));
        o.Set(Interlace, 2u); // progressive
        return o;
    }

    public static nint CreateDecoder()
    {
        Guid c = DecoderClass, i = TransformId;
        nint o;
        Check(CoCreateInstance(&c, 0, 1, &i, &o));
        return o;
    }

    public static nint CreateWriter(string path)
    {
        nint w;
        Check(MFCreateSinkWriterFromURL(path, 0, 0, &w));
        return w;
    }
}
