using System;
using System.Runtime.InteropServices;

namespace Lynx.Setup {
    public static class SetupTaskbar {
        private static readonly Guid AppUserModel = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");
        private const uint RelaunchCommand = 2, RelaunchIcon = 3, RelaunchDisplayName = 4, AppId = 5;

        [StructLayout(LayoutKind.Sequential)]
        private struct PropertyKey {
            public Guid Format;
            public uint Id;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct PropVariant {
            public ushort Type, Reserved1, Reserved2, Reserved3;
            public IntPtr String, Padding;
        }

        [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"),
         InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        private interface IPropertyStore {
            void GetCount(out uint count);
            void GetAt(uint index, out PropertyKey key);
            void GetValue(ref PropertyKey key, out PropVariant value);
            void SetValue(ref PropertyKey key, ref PropVariant value);
            void Commit();
        }

        [DllImport("shell32.dll", PreserveSig = false)]
        private static extern void SHGetPropertyStoreForWindow(IntPtr window, ref Guid iid,
            [MarshalAs(UnmanagedType.Interface)] out IPropertyStore store);

        private static void Set(IPropertyStore store, uint id, string text) {
            var key = new PropertyKey { Format = AppUserModel, Id = id };
            var value = new PropVariant();
            if (text != null) {
                value.Type = 31; // VT_LPWSTR. VT_EMPTY removes the window property.
                value.String = Marshal.StringToCoTaskMemUni(text);
            }
            try { store.SetValue(ref key, ref value); }
            finally { Marshal.FreeCoTaskMem(value.String); }
        }

        // Point Explorer to the outer NSIS executable, which also owns the installer's icon.
        // A null path releases the window properties before the HWND is destroyed.
        public static void SetIdentity(IntPtr window, string installer, string title) {
            var iid = typeof(IPropertyStore).GUID;
            IPropertyStore store;
            SHGetPropertyStoreForWindow(window, ref iid, out store);
            try {
                Set(store, RelaunchCommand, installer == null ? null : "\"" + installer + "\"");
                Set(store, RelaunchIcon, installer == null ? null : installer + ",0");
                Set(store, RelaunchDisplayName, title);
                // Assign the ID last so that Explorer sees all three properties on its first refresh.
                Set(store, AppId, installer == null ? null : "DshanPI.LYNXImager.Setup");
                store.Commit();
            }
            finally { Marshal.ReleaseComObject(store); }
        }

        public static void ClearIdentity(IntPtr window) {
            SetIdentity(window, null, null);
        }
    }
}
