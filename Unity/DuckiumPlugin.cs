using BepInEx;
using BepInEx.Logging;

namespace Duckium
{
    [BepInPlugin(GUID, "Duckium", VERSION)]
    public class DuckiumPlugin : BaseUnityPlugin
    {
        public const string GUID = "com.hj.duckium";
        public const string VERSION = "1.0.0";

        internal static ManualLogSource Log;

        private void Awake()
        {
            Log = Logger;
            if (!DuckiumNative.Installed)
            {
                Log.LogError("Duckium.dll is missing. It should be at " + DuckiumNative.DllPath);
            }
        }
    }
}
