using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace Duckium
{
    internal static class DuckiumNative
    {
        private const string DLL = "duckium";

        private static bool _loadTried;
        private static bool _loaded;

        public static string LoadError { get; private set; }

        public static bool Started { get; set; }

        public static string DllPath
        {
            get { return Path.Combine(Path.GetDirectoryName(typeof(DuckiumNative).Assembly.Location), "Duckium.dll"); }
        }

        public static bool Installed
        {
            get { return File.Exists(DllPath); }
        }

        [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern IntPtr LoadLibraryW(string path);

        [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern IntPtr LoadLibraryExW(string path, IntPtr file, uint flags);

        private const uint LOAD_WITH_ALTERED_SEARCH_PATH = 8;

        public static bool Load()
        {
            if (_loadTried)
            {
                return _loaded;
            }

            _loadTried = true;
            if (!Installed)
            {
                LoadError = "Duckium.dll is missing. Reinstall Duckium";
                return false;
            }

            string directory = Path.GetDirectoryName(DllPath);
            foreach (string library in new string[] { "libGLESv2.dll", "libEGL.dll" })
            {
                if (LoadLibraryExW(Path.Combine(directory, library), IntPtr.Zero, LOAD_WITH_ALTERED_SEARCH_PATH) == IntPtr.Zero)
                {
                    DuckiumPlugin.Log.LogWarning(
                        library
                            + " couldn't be loaded (Windows error "
                            + Marshal.GetLastWin32Error()
                            + "). Reinstall Duckium if the page doesn't open."
                    );
                }
            }

            IntPtr module = LoadLibraryW(DllPath);
            if (module == IntPtr.Zero)
            {
                LoadError = "LoadLibrary failed with error " + Marshal.GetLastWin32Error();
                return false;
            }

            _loaded = true;
            return true;
        }

        public static byte[] Utf8(string text)
        {
            return Encoding.UTF8.GetBytes((text ?? "") + "\0");
        }

        private static readonly char[] TextBuffer = new char[4096];

        public static string ReadText(Func<char[], int, int> reader)
        {
            char[] buffer = TextBuffer;
            int length = reader(buffer, buffer.Length);
            if (length < -1)
            {
                buffer = new char[-length + 1];
                length = reader(buffer, buffer.Length);
            }

            if (length <= 0)
            {
                return null;
            }

            return new string(buffer, 0, length);
        }

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern int duckium_start(byte[] url, int width, int height, int gameFrames);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_stop();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern int duckium_status();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern uint duckium_reload_count();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern int duckium_cursor();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_set_scale(float scale);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_resize(int width, int height);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_load(byte[] url);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_run_script(byte[] script);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_mouse_move(float x, float y);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_mouse_button(int button, int down, float x, float y);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_mouse_leave();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_scroll(float dx, float dy, float x, float y);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_key(int down, byte[] key, byte[] code, uint modifiers);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_begin_frame();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern ulong duckium_frame_count();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern void duckium_use_cpu_output();

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl)]
        public static extern ulong duckium_copy_pixels([Out] byte[] pixels, int width, int height, ulong sequence);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl, CharSet = CharSet.Unicode)]
        public static extern int duckium_frame_texture([Out] char[] name, int capacity, out int width, out int height);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl, CharSet = CharSet.Unicode)]
        public static extern int duckium_next_message([Out] char[] buffer, int capacity);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl, CharSet = CharSet.Unicode)]
        public static extern int duckium_next_warning([Out] char[] buffer, int capacity);

        [DllImport(DLL, CallingConvention = CallingConvention.Cdecl, CharSet = CharSet.Unicode)]
        public static extern int duckium_last_error([Out] char[] buffer, int capacity);

        public static string LastError()
        {
            return ReadText(
                delegate(char[] buffer, int capacity)
                {
                    return duckium_last_error(buffer, capacity);
                }
            );
        }
    }
}
