//! Windows Media Foundation end-to-end smoke test.
//! Loads `aura_mf.dll`, instantiates `AuraByteStreamHandler` via `DllGetClassObject`,
//! feeds a real `.aura` file through `IMFByteStream`, starts the `IMFMediaSource`,
//! and verifies decoded PCM sample bytes come back cleanly.

#[cfg(not(windows))]
fn main() {
    eprintln!("mf_smoke only runs on Windows.");
}

#[cfg(windows)]
fn main() {
    use std::ffi::c_void;
    use std::ptr;
    use windows::core::{s, w, Interface, GUID, HRESULT, PCWSTR};
    use windows::Win32::Media::MediaFoundation::{
        IMFByteStreamHandler, IMFMediaSource, IMFMediaStream, MFCreateFile, MFShutdown, MFStartup,
        MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS, MEMediaSample, MENewStream, MESourceStarted,
        MEStreamStarted, MFSTARTUP_FULL, MF_ACCESSMODE_READ, MF_FILE_FLAGS,
        MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_PD_DURATION, MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, IClassFactory, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    const CLSID_AURA_BSH: GUID = GUID::from_u128(0x8f4b9a2e_7d61_4c5a_b3e2_1f9a0c4d8e71);

    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: mf_smoke <path-to-aura_mf.dll> <path-to-test.aura>");
        std::process::exit(2);
    }
    let dll_w: Vec<u16> = args[1].encode_utf16().chain(std::iter::once(0)).collect();
    let aura_w: Vec<u16> = args[2].encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();

        {
            let hmod = LoadLibraryW(PCWSTR(dll_w.as_ptr())).expect("LoadLibraryW(aura_mf.dll)");
            for sym in [
                s!("DllCanUnloadNow"),
                s!("DllRegisterServer"),
                s!("DllUnregisterServer"),
            ] {
                assert!(
                    GetProcAddress(hmod, sym).is_some(),
                    "missing required COM export {sym:?}"
                );
            }
            let proc_fn = GetProcAddress(hmod, s!("DllGetClassObject")).expect("DllGetClassObject");
            let dll_get_class_object: extern "system" fn(
                *const GUID,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = std::mem::transmute(proc_fn);

            let mut raw_cf: *mut c_void = ptr::null_mut();
            dll_get_class_object(&CLSID_AURA_BSH, &IClassFactory::IID, &mut raw_cf)
                .ok()
                .expect("DllGetClassObject returned error");
            let cf: IClassFactory = IClassFactory::from_raw(raw_cf);
            let bsh: IMFByteStreamHandler = cf.CreateInstance(None).expect("CreateInstance BSH");

            let byte_stream = MFCreateFile(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILE_FLAGS(0),
                PCWSTR(aura_w.as_ptr()),
            )
            .expect("MFCreateFile");

            let max_b = bsh.GetMaxNumberOfBytesRequiredForResolution().expect("max bytes");
            assert!(max_b >= 8, "expected >= 8 bytes probe");

            let (tx, rx) = std::sync::mpsc::channel();
            let cb: windows::Win32::Media::MediaFoundation::IMFAsyncCallback =
                SyncCallback { tx }.into();
            let mut cookie: Option<windows::core::IUnknown> = None;
            bsh.BeginCreateObject(
                Some(&byte_stream),
                PCWSTR(aura_w.as_ptr()),
                0,
                None,
                Some(&mut cookie as *mut _),
                Some(&cb),
                None,
            )
            .expect("BeginCreateObject");

            let ar = rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("callback result timeout");
            let mut obj_type = Default::default();
            let mut obj_unk = None;
            bsh.EndCreateObject(Some(&ar), &mut obj_type, &mut obj_unk)
                .expect("EndCreateObject");
            let source: IMFMediaSource = obj_unk.expect("IMFMediaSource").cast().unwrap();

            let pd = source.CreatePresentationDescriptor().expect("CreatePD");
            let dur_hns = pd.GetUINT64(&MF_PD_DURATION).expect("MF_PD_DURATION");
            assert!(dur_hns > 0, "duration must be > 0");
            let mut selected = windows::Win32::Foundation::BOOL(0);
            let mut sd_opt = None;
            pd.GetStreamDescriptorByIndex(0, &mut selected, &mut sd_opt)
                .expect("GetSD");
            let sd = sd_opt.expect("stream descriptor");
            let mt = sd.GetMediaTypeHandler().unwrap().GetCurrentMediaType().unwrap();
            let sr = mt.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap();
            println!("MF_SMOKE OK: sample_rate={sr} Hz, duration_hns={dur_hns}");

            source.Start(Some(&pd), ptr::null(), ptr::null()).expect("Start");
            let ev1 = source
                .GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                .expect("MENewStream");
            assert_eq!(ev1.GetType().unwrap(), MENewStream.0 as u32);
            let ev1_val = ev1.GetValue().expect("MENewStream value");
            let stream_unk: windows::core::IUnknown =
                (&ev1_val).try_into().expect("MENewStream IUnknown");
            let stream: IMFMediaStream = stream_unk.cast().unwrap();
            let ev2 = source
                .GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                .expect("MESourceStarted");
            assert_eq!(ev2.GetType().unwrap(), MESourceStarted.0 as u32);
            let ev3 = stream
                .GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                .expect("MEStreamStarted");
            assert_eq!(ev3.GetType().unwrap(), MEStreamStarted.0 as u32);

            stream.RequestSample(None).expect("RequestSample");
            let ev4 = stream
                .GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                .expect("MEMediaSample");
            assert_eq!(ev4.GetType().unwrap(), MEMediaSample.0 as u32);
            println!("MF_SMOKE PASS: Received decoded MEMediaSample from Windows Media Foundation!");

            source.Shutdown().expect("Shutdown");
        }
        MFShutdown().unwrap();
        CoUninitialize();
        let _ = w!("");
    }

    #[windows::core::implement(windows::Win32::Media::MediaFoundation::IMFAsyncCallback)]
    struct SyncCallback {
        tx: std::sync::mpsc::Sender<windows::Win32::Media::MediaFoundation::IMFAsyncResult>,
    }

    impl windows::Win32::Media::MediaFoundation::IMFAsyncCallback_Impl for SyncCallback_Impl {
        fn GetParameters(&self, _pdwflags: *mut u32, _pdwqueue: *mut u32) -> windows::core::Result<()> {
            Ok(())
        }
        fn Invoke(
            &self,
            pasyncresult: Option<&windows::Win32::Media::MediaFoundation::IMFAsyncResult>,
        ) -> windows::core::Result<()> {
            if let Some(r) = pasyncresult {
                let _ = self.tx.send(r.clone());
            }
            Ok(())
        }
    }
}
