package za.co.hbit.droiddeck.helper;

import android.content.ClipData;
import android.content.ClipDescription;
import android.os.IBinder;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.Base64;

/**
 * DroidDeck clipboard helper. Pushed to /data/local/tmp and started with
 *   CLASSPATH=/data/local/tmp/droiddeck-helper.jar app_process / za.co.hbit.droiddeck.helper.Main serve
 * It runs as the shell user (like scrcpy-server), so Android's background
 * clipboard restriction for apps does not apply.
 *
 * Protocol (line based, UTF-8):
 *   stdout: READY <sdk> | TEXT <b64> | OK | ERR <msg>
 *   Text only (Hardus's decision D1): image clips are not reported.
 *   stdin:  SET <b64> | GET | QUIT
 */
public final class Main {
    private static final String PKG = "com.android.shell";
    private static final PrintStream OUT = new PrintStream(System.out, true);
    private static Object clipboard;
    private static volatile boolean running = true;
    private static volatile String lastSetText = null;

    public static void main(String[] args) throws Exception {
        String mode = args.length > 0 ? args[0] : "serve";
        clipboard = getService();
        if (clipboard == null) {
            OUT.println("ERR no clipboard service");
            return;
        }
        switch (mode) {
            case "get":
                emitCurrent(true);
                return;
            case "set":
                if (args.length > 1) {
                    setText(new String(Base64.getDecoder().decode(args[1]), StandardCharsets.UTF_8));
                    OUT.println("OK");
                }
                return;
            default:
                serve();
        }
    }

    private static void serve() throws Exception {
        OUT.println("READY " + android.os.Build.VERSION.SDK_INT);
        Thread reader = new Thread(() -> {
            try (BufferedReader br = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8))) {
                String line;
                while (running && (line = br.readLine()) != null) {
                    handle(line.trim());
                }
            } catch (Exception e) {
                OUT.println("ERR " + oneLine(e));
            }
            running = false;
        });
        reader.setDaemon(true);
        reader.start();

        // Start from the current clip without reporting it: connecting a phone
        // must not overwrite the desktop clipboard with whatever is on the phone.
        long lastStamp = Long.MIN_VALUE;
        String lastText = null;
        try {
            ClipDescription d0 = getDescription();
            if (d0 != null) lastStamp = d0.getTimestamp();
        } catch (Throwable ignored) {
        }
        try {
            lastText = currentText();
        } catch (Throwable ignored) {
        }
        while (running) {
            try {
                ClipDescription d = getDescription();
                long stamp = d == null ? 0 : d.getTimestamp();
                if (d != null && stamp != lastStamp) {
                    lastStamp = stamp;
                    String t = emitCurrent(false);
                    if (t != null) lastText = t;
                }
            } catch (Throwable t) {
                // Fall back to comparing text when descriptions are unavailable.
                try {
                    String cur = currentText();
                    if (cur != null && !cur.equals(lastText)) {
                        lastText = cur;
                        if (cur.equals(lastSetText)) lastSetText = null; // our own write, once
                        else { lastSetText = null; emitText(cur); }
                    }
                } catch (Throwable ignored) {
                }
            }
            Thread.sleep(400);
        }
    }

    private static void handle(String line) {
        try {
            if (line.startsWith("SET ")) {
                String text = new String(Base64.getDecoder().decode(line.substring(4)), StandardCharsets.UTF_8);
                lastSetText = text;
                setText(text);
                OUT.println("OK");
            } else if (line.equals("GET")) {
                emitCurrent(true);
            } else if (line.equals("QUIT")) {
                running = false;
                System.exit(0);
            }
        } catch (Throwable e) {
            OUT.println("ERR " + oneLine(e));
        }
    }

    /** Emit the current clip. Returns its text if it was text. */
    private static String emitCurrent(boolean force) throws Exception {
        ClipData clip = getClip();
        if (clip == null || clip.getItemCount() == 0) {
            // Android hands the shell no clip while the phone is locked.
            if (force) OUT.println("ERR The phone's clipboard is empty, or the phone is locked");
            return null;
        }
        ClipData.Item item = clip.getItemAt(0);
        ClipDescription desc = clip.getDescription();
        if (item.getUri() != null && desc != null && desc.getMimeTypeCount() > 0) {
            String mime = desc.getMimeType(0);
            if (mime != null && mime.startsWith("image/")) {
                if (force) OUT.println("ERR The phone's clipboard holds an image; DroidDeck syncs text only");
                return null;
            }
        }
        CharSequence cs = item.getText();
        if (cs == null && item.getHtmlText() != null) cs = item.getHtmlText();
        if (cs == null || cs.length() == 0) {
            if (force) OUT.println("ERR The phone's clipboard holds no text");
            return null;
        }
        String text = cs.toString();
        // Our own write is dropped once; after that the same text copied again on
        // the phone is reported like any other copy.
        if (!force && text.equals(lastSetText)) {
            lastSetText = null;
            return text;
        }
        lastSetText = null;
        emitText(text);
        return text;
    }

    private static void emitText(String text) {
        OUT.println("TEXT " + b64(text));
    }

    private static String currentText() throws Exception {
        ClipData clip = getClip();
        if (clip == null || clip.getItemCount() == 0) return null;
        CharSequence cs = clip.getItemAt(0).getText();
        return cs == null ? null : cs.toString();
    }

    private static String b64(String s) {
        return Base64.getEncoder().encodeToString(s.getBytes(StandardCharsets.UTF_8));
    }

    private static String oneLine(Throwable e) {
        Throwable c = e.getCause() != null ? e.getCause() : e;
        return (c.getClass().getSimpleName() + ": " + c.getMessage()).replace('\n', ' ');
    }

    // ---------------- hidden-API access via reflection ----------------

    private static Object getService() throws Exception {
        Class<?> sm = Class.forName("android.os.ServiceManager");
        IBinder b = (IBinder) sm.getMethod("getService", String.class).invoke(null, "clipboard");
        if (b == null) return null;
        Class<?> stub = Class.forName("android.content.IClipboard$Stub");
        return stub.getMethod("asInterface", IBinder.class).invoke(null, b);
    }

    /**
     * IClipboard method signatures differ between Android versions and OEMs
     * (package, attributionTag, userId, deviceId…). Find the method by name and
     * fill parameters by type: first String = package, other Strings = null,
     * ints = 0 (user 0 / default device), booleans = false.
     */
    private static Object call(String name, Object first) throws Exception {
        Method best = null;
        for (Method m : clipboard.getClass().getMethods()) {
            if (!m.getName().equals(name)) continue;
            Class<?>[] p = m.getParameterTypes();
            if (first != null && (p.length == 0 || !p[0].isInstance(first))) continue;
            if (best == null || p.length > best.getParameterTypes().length) best = m;
        }
        if (best == null) throw new NoSuchMethodException(name);
        Class<?>[] p = best.getParameterTypes();
        Object[] a = new Object[p.length];
        boolean pkgSet = false;
        for (int i = 0; i < p.length; i++) {
            if (i == 0 && first != null) {
                a[i] = first;
            } else if (p[i] == String.class) {
                a[i] = pkgSet ? null : PKG;
                pkgSet = true;
            } else if (p[i] == int.class) {
                a[i] = 0;
            } else if (p[i] == boolean.class) {
                a[i] = false;
            } else {
                a[i] = null;
            }
        }
        return best.invoke(clipboard, a);
    }

    private static ClipData getClip() throws Exception {
        return (ClipData) call("getPrimaryClip", null);
    }

    private static ClipDescription getDescription() throws Exception {
        return (ClipDescription) call("getPrimaryClipDescription", null);
    }

    private static void setText(String text) throws Exception {
        ClipData clip = ClipData.newPlainText(null, text);
        call("setPrimaryClip", clip);
    }
}
