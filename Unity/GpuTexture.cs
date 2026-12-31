using System;
using System.Runtime.InteropServices;
using UnityEngine;

namespace Duckium
{
    internal sealed class GpuTexture
    {
        private const uint DXGI_SHARED_RESOURCE_READ = 0x80000000;
        private const uint DXGI_FORMAT_R8G8B8A8_UNORM = 28;
        private const uint DXGI_FORMAT_R8G8B8A8_UNORM_SRGB = 29;
        private const uint D3D11_SRV_DIMENSION_TEXTURE2D = 4;

        private static Guid IID_ID3D11Device1 = new Guid("a04bfb29-08ef-43d6-a49c-a9bdbdcbe686");
        private static Guid IID_ID3D11Texture2D = new Guid("6f15aaf2-d208-4e89-9ab4-489535d34f9c");

        [UnmanagedFunctionPointer(CallingConvention.StdCall)]
        private delegate int QueryInterfaceFn(IntPtr self, ref Guid id, out IntPtr result);

        [UnmanagedFunctionPointer(CallingConvention.StdCall)]
        private delegate uint ReleaseFn(IntPtr self);

        [UnmanagedFunctionPointer(CallingConvention.StdCall)]
        private delegate void GetDeviceFn(IntPtr self, out IntPtr device);

        [UnmanagedFunctionPointer(CallingConvention.StdCall, CharSet = CharSet.Unicode)]
        private delegate int OpenSharedResourceByNameFn(IntPtr self, string name, uint access, ref Guid id, out IntPtr resource);

        [UnmanagedFunctionPointer(CallingConvention.StdCall)]
        private delegate int CreateShaderResourceViewFn(IntPtr self, IntPtr resource, uint[] desc, out IntPtr view);

        private IntPtr _texture;
        private IntPtr _view;

        public Texture2D Texture { get; private set; }

        public string LastError { get; private set; }

        public bool TryOpen(Texture anyUnityTexture, string name, int width, int height)
        {
            IntPtr device = IntPtr.Zero;
            IntPtr device1 = IntPtr.Zero;
            try
            {
                IntPtr unityResource = anyUnityTexture.GetNativeTexturePtr();
                if (unityResource == IntPtr.Zero)
                {
                    LastError = "no native texture";
                    return false;
                }

                Call<GetDeviceFn>(unityResource, 3)(unityResource, out device);
                Guid device1Id = IID_ID3D11Device1;
                int hr = Call<QueryInterfaceFn>(device, 0)(device, ref device1Id, out device1);
                if (hr < 0)
                {
                    LastError = "the game's DirectX 11 device has no ID3D11Device1 (0x" + hr.ToString("X8") + ")";
                    return false;
                }

                Guid textureId = IID_ID3D11Texture2D;
                hr = Call<OpenSharedResourceByNameFn>(device1, 49)(
                    device1,
                    name,
                    DXGI_SHARED_RESOURCE_READ,
                    ref textureId,
                    out IntPtr texture
                );
                if (hr < 0)
                {
                    LastError = "shared texture " + name + " not available yet (0x" + hr.ToString("X8") + ")";
                    return false;
                }

                bool linear = QualitySettings.activeColorSpace == ColorSpace.Linear;
                uint format = linear ? DXGI_FORMAT_R8G8B8A8_UNORM_SRGB : DXGI_FORMAT_R8G8B8A8_UNORM;
                uint[] desc = new uint[] { format, D3D11_SRV_DIMENSION_TEXTURE2D, 0, 1, 0, 0 };
                hr = Call<CreateShaderResourceViewFn>(device, 7)(device, texture, desc, out IntPtr view);
                if (hr < 0)
                {
                    Call<ReleaseFn>(texture, 2)(texture);
                    LastError = "CreateShaderResourceView failed (0x" + hr.ToString("X8") + ")";
                    return false;
                }

                _texture = texture;
                _view = view;
                Texture = Texture2D.CreateExternalTexture(width, height, TextureFormat.RGBA32, false, false, view);
                Texture.name = "ExpansionStore_GpuStore";
                LastError = null;
                return true;
            }
            catch (Exception error)
            {
                Dispose();
                LastError = error.GetType().Name + ": " + error.Message;
                return false;
            }
            finally
            {
                if (device1 != IntPtr.Zero)
                {
                    Call<ReleaseFn>(device1, 2)(device1);
                }

                if (device != IntPtr.Zero)
                {
                    Call<ReleaseFn>(device, 2)(device);
                }
            }
        }

        public void Dispose()
        {
            if (Texture != null)
            {
                UnityEngine.Object.Destroy(Texture);
                Texture = null;
            }

            if (_view != IntPtr.Zero)
            {
                Call<ReleaseFn>(_view, 2)(_view);
                _view = IntPtr.Zero;
            }

            if (_texture != IntPtr.Zero)
            {
                Call<ReleaseFn>(_texture, 2)(_texture);
                _texture = IntPtr.Zero;
            }
        }

        private static T Call<T>(IntPtr comObject, int slot)
            where T : class
        {
            IntPtr table = Marshal.ReadIntPtr(comObject);
            IntPtr method = Marshal.ReadIntPtr(table, slot * IntPtr.Size);
            return Marshal.GetDelegateForFunctionPointer(method, typeof(T)) as T;
        }
    }
}
