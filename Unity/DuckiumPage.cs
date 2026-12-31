using System;
using Newtonsoft.Json.Linq;
using UnityEngine;
using UnityEngine.UI;

namespace Duckium
{
    public sealed class DuckiumPage : MonoBehaviour
    {
        private const string BLANK_PAGE = "about:blank";
        private const float PICTURE_TIMEOUT_SECONDS = 10f;

        private static readonly KeyCode[] NamedKeys = new KeyCode[]
        {
            KeyCode.Escape,
            KeyCode.Tab,
            KeyCode.LeftArrow,
            KeyCode.RightArrow,
            KeyCode.UpArrow,
            KeyCode.DownArrow,
            KeyCode.Delete,
            KeyCode.Home,
            KeyCode.End,
            KeyCode.PageUp,
            KeyCode.PageDown,
        };

        private static readonly string[] NamedKeyNames = new string[]
        {
            "Escape",
            "Tab",
            "ArrowLeft",
            "ArrowRight",
            "ArrowUp",
            "ArrowDown",
            "Delete",
            "Home",
            "End",
            "PageUp",
            "PageDown",
        };

        private static readonly KeyCode[] ShortcutKeys = new KeyCode[] { KeyCode.A, KeyCode.C, KeyCode.V, KeyCode.X, KeyCode.Z };

        private static DuckiumPage _current;

        public static bool IsInstalled
        {
            get { return DuckiumNative.Installed; }
        }

        public static bool IsInUse
        {
            get { return _current != null; }
        }

        public RawImage View;

        public bool SmoothScrolling = true;

        public float Scale = 1f;

        public bool AcceptInput = true;

        public Action Loaded;

        public Action<string, string> Message;

        public bool Failed { get; private set; }

        public string FailReason { get; private set; }

        private int _width;
        private int _height;
        private uint _reloadCount;
        private bool _loadReported;
        private float _loadedAt;
        private Texture2D _probe;
        private GpuTexture _gpu;
        private Texture2D _cpuTexture;
        private byte[] _pixels;
        private ulong _pixelSequence;
        private string _textureName;
        private string _textureError;
        private readonly ScrollEaser _easer = new ScrollEaser();
        private Vector2 _lastMouse = new Vector2(-1f, -1f);
        private readonly char[] _nameBuffer = new char[256];

        public bool Begin(string url, int width, int height)
        {
            if (_current != null && _current != this)
            {
                Fail("another page is open");
                return false;
            }

            _width = width;
            _height = height;

            if (!DuckiumNative.Load())
            {
                Fail(DuckiumNative.LoadError);
                return false;
            }

            _probe = new Texture2D(1, 1, TextureFormat.RGBA32, false);
            _probe.Apply();

            DuckiumNative.duckium_set_scale(Scale);
            _reloadCount = DuckiumNative.duckium_reload_count();

            if (DuckiumNative.Started)
            {
                DuckiumNative.duckium_resize(width, height);
                DuckiumNative.duckium_load(DuckiumNative.Utf8(url));
            }
            else
            {
                if (DuckiumNative.duckium_start(DuckiumNative.Utf8(url), width, height, 1) == 0)
                {
                    Fail("start failed: " + DuckiumNative.LastError());
                    return false;
                }
                DuckiumNative.Started = true;
            }

            _current = this;
            View.uvRect = new Rect(0f, 0f, 1f, 1f);
            return true;
        }

        public void RunScript(string script)
        {
            if (_current == this)
            {
                DuckiumNative.duckium_run_script(DuckiumNative.Utf8(script));
            }
        }

        private void Fail(string reason)
        {
            Failed = true;
            FailReason = reason;
            DuckiumPlugin.Log.LogWarning("page failed: " + reason);
        }

        private void Update()
        {
            if (Failed || !DuckiumNative.Started)
            {
                return;
            }

            DuckiumNative.duckium_begin_frame();
            LogWarnings();

            uint reloadCount = DuckiumNative.duckium_reload_count();
            if (reloadCount != _reloadCount)
            {
                _reloadCount = reloadCount;
                _loadReported = false;
            }

            int status = DuckiumNative.duckium_status();
            if (status < 0)
            {
                Fail(DuckiumNative.LastError());
                return;
            }

            if (status == 2 && !_loadReported)
            {
                _loadReported = true;
                _loadedAt = Time.unscaledTime;
                if (Loaded != null)
                {
                    Loaded();
                }
            }

            UpdateTexture();
            ReadMessages();

            if (_loadReported && _textureName == null && _cpuTexture == null && Time.unscaledTime - _loadedAt > PICTURE_TIMEOUT_SECONDS)
            {
                Fail("no picture from the graphics card: " + (_textureError ?? DuckiumNative.LastError()));
                return;
            }

            if (!AcceptInput)
            {
                _lastMouse = new Vector2(-1f, -1f);
                return;
            }

            if (!Application.isFocused)
            {
                return;
            }

            SendMouse();
            SendScroll();
            SendKeys();
        }

        private void UpdateTexture()
        {
            int width;
            int height;
            int length = DuckiumNative.duckium_frame_texture(_nameBuffer, _nameBuffer.Length, out width, out height);
            if (length == 0 && width > 0 && height > 0)
            {
                UpdateCpuTexture(width, height);
                return;
            }
            if (length <= 0)
            {
                return;
            }

            if (IsCurrentTexture(length))
            {
                return;
            }

            string name = new string(_nameBuffer, 0, length);
            GpuTexture gpu = new GpuTexture();
            if (!gpu.TryOpen(_probe, name, width, height))
            {
                if (gpu.LastError != _textureError)
                {
                    _textureError = gpu.LastError;
                    DuckiumPlugin.Log.LogWarning("Shared texture unavailable, switching to CPU upload: " + gpu.LastError);
                    DuckiumNative.duckium_use_cpu_output();
                }
                return;
            }

            if (_gpu != null)
            {
                _gpu.Dispose();
            }

            _gpu = gpu;
            _textureName = name;
            View.texture = gpu.Texture;
        }

        private bool IsCurrentTexture(int length)
        {
            if (_textureName == null || _textureName.Length != length)
            {
                return false;
            }

            for (int i = 0; i < length; i++)
            {
                if (_textureName[i] != _nameBuffer[i])
                {
                    return false;
                }
            }
            return true;
        }

        private void UpdateCpuTexture(int width, int height)
        {
            int length = checked(width * height * 4);
            if (_pixels == null || _pixels.Length != length)
            {
                _pixels = new byte[length];
            }

            ulong sequence = DuckiumNative.duckium_copy_pixels(_pixels, width, height, _pixelSequence);
            if (sequence == 0)
            {
                return;
            }
            _pixelSequence = sequence;

            if (_cpuTexture == null || _cpuTexture.width != width || _cpuTexture.height != height)
            {
                if (_cpuTexture != null)
                {
                    Destroy(_cpuTexture);
                }
                _cpuTexture = new Texture2D(width, height, TextureFormat.RGBA32, false);
                View.texture = _cpuTexture;
                if (_gpu != null)
                {
                    _gpu.Dispose();
                    _gpu = null;
                }
            }
            _cpuTexture.LoadRawTextureData(_pixels);
            _cpuTexture.Apply(false);
        }

        private static void LogWarnings()
        {
            while (true)
            {
                string warning = DuckiumNative.ReadText(
                    delegate(char[] buffer, int capacity)
                    {
                        return DuckiumNative.duckium_next_warning(buffer, capacity);
                    }
                );
                if (warning == null)
                {
                    return;
                }
                DuckiumPlugin.Log.LogWarning(warning);
            }
        }

        private void ReadMessages()
        {
            while (true)
            {
                string json = DuckiumNative.ReadText(
                    delegate(char[] buffer, int capacity)
                    {
                        return DuckiumNative.duckium_next_message(buffer, capacity);
                    }
                );
                if (json == null)
                {
                    return;
                }

                string name;
                string argument = null;
                try
                {
                    JArray parts = JArray.Parse(json);
                    name = (string)parts[0];
                    if (parts.Count > 1)
                    {
                        argument = (string)parts[1];
                    }
                }
                catch (Exception error)
                {
                    DuckiumPlugin.Log.LogWarning("the page sent a message Duckium couldn't read: " + error.Message);
                    continue;
                }

                if (Message != null)
                {
                    Message(name, argument);
                }
            }
        }

        private Vector2 PagePoint()
        {
            Vector3 mouse = Input.mousePosition;
            float x = mouse.x * _width / Screen.width;
            float y = (Screen.height - mouse.y) * _height / Screen.height;
            return new Vector2(x, y);
        }

        private void SendMouse()
        {
            Vector2 point = PagePoint();
            if (point != _lastMouse)
            {
                _lastMouse = point;
                DuckiumNative.duckium_mouse_move(point.x, point.y);
            }

            for (int button = 0; button < 3; button++)
            {
                if (Input.GetMouseButtonDown(button))
                {
                    DuckiumNative.duckium_mouse_button(button, 1, point.x, point.y);
                }
                if (Input.GetMouseButtonUp(button))
                {
                    DuckiumNative.duckium_mouse_button(button, 0, point.x, point.y);
                }
            }
        }

        private void SendScroll()
        {
            int pixels = _easer.NextPixels(Input.mouseScrollDelta.y, _height, SmoothScrolling, Time.unscaledDeltaTime);
            if (pixels == 0)
            {
                return;
            }

            Vector2 point = PagePoint();
            DuckiumNative.duckium_scroll(0f, -pixels, point.x, point.y);
        }

        private static uint Modifiers()
        {
            uint bits = 0;
            if (Input.GetKey(KeyCode.LeftShift) || Input.GetKey(KeyCode.RightShift))
            {
                bits |= 1;
            }
            if (Input.GetKey(KeyCode.LeftControl) || Input.GetKey(KeyCode.RightControl))
            {
                bits |= 2;
            }
            if (Input.GetKey(KeyCode.LeftAlt) || Input.GetKey(KeyCode.RightAlt))
            {
                bits |= 4;
            }
            return bits;
        }

        private static void SendKey(bool down, string key, string code, uint modifiers)
        {
            DuckiumNative.duckium_key(down ? 1 : 0, DuckiumNative.Utf8(key), DuckiumNative.Utf8(code), modifiers);
        }

        private void SendKeys()
        {
            uint modifiers = Modifiers();

            for (int i = 0; i < NamedKeys.Length; i++)
            {
                if (Input.GetKeyDown(NamedKeys[i]))
                {
                    SendKey(true, NamedKeyNames[i], NamedKeyNames[i], modifiers);
                }
                if (Input.GetKeyUp(NamedKeys[i]))
                {
                    SendKey(false, NamedKeyNames[i], NamedKeyNames[i], modifiers);
                }
            }

            if ((modifiers & 2) != 0)
            {
                foreach (KeyCode shortcut in ShortcutKeys)
                {
                    if (Input.GetKeyDown(shortcut))
                    {
                        string letter = shortcut.ToString().ToLowerInvariant();
                        string code = "Key" + shortcut.ToString();
                        SendKey(true, letter, code, modifiers);
                        SendKey(false, letter, code, modifiers);
                    }
                }
                return;
            }

            foreach (char typed in Input.inputString)
            {
                if (typed == '\b')
                {
                    SendKey(true, "Backspace", "Backspace", modifiers);
                    SendKey(false, "Backspace", "Backspace", modifiers);
                }
                else if (typed == '\n' || typed == '\r')
                {
                    SendKey(true, "Enter", "Enter", modifiers);
                    SendKey(false, "Enter", "Enter", modifiers);
                }
                else if (!char.IsControl(typed))
                {
                    string text = typed.ToString();
                    SendKey(true, text, "", modifiers);
                    SendKey(false, text, "", modifiers);
                }
            }
        }

        private void OnDestroy()
        {
            if (_current == this)
            {
                _current = null;
                DuckiumNative.duckium_mouse_leave();
                DuckiumNative.duckium_load(DuckiumNative.Utf8(BLANK_PAGE));
            }

            if (_gpu != null)
            {
                _gpu.Dispose();
                _gpu = null;
            }

            if (_cpuTexture != null)
            {
                Destroy(_cpuTexture);
                _cpuTexture = null;
            }

            if (_probe != null)
            {
                Destroy(_probe);
                _probe = null;
            }
        }
    }
}
