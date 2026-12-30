//! Windows Media Foundation COM plugin (`aura_mf.dll`) enabling Windows Media Player Legacy
//! (`wmplayer.exe`) and Win32 Media Foundation applications to natively decode & play `.aura` files.

#[cfg(windows)]
pub mod decoder;

#[cfg(windows)]
mod win_impl {
    use crate::decoder::{decode_bytes_for_mf, DecodedStream, MAX_INPUT_BYTES};
    use std::ffi::c_void;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::ptr;
    use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use windows::core::{
        implement, Error, IUnknown, IUnknownImpl, Interface, Result, GUID, HRESULT, PCWSTR,
        PROPVARIANT,
    };
    use windows::Win32::Foundation::{
        BOOL, CLASS_E_CLASSNOTAVAILABLE, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, HINSTANCE,
        S_FALSE, S_OK,
    };
    use windows::Win32::Media::MediaFoundation::{
        IMFAsyncCallback, IMFAsyncResult, IMFByteStream, IMFByteStreamHandler,
        IMFByteStreamHandler_Impl, IMFMediaEvent, IMFMediaEventGenerator_Impl, IMFMediaSource,
        IMFMediaSource_Impl, IMFMediaStream, IMFMediaStream_Impl, IMFPresentationDescriptor,
        IMFStreamDescriptor, MFAudioFormat_Float, MFAudioFormat_PCM, MFCreateAsyncResult,
        MFCreateEventQueue, MFCreateMediaType, MFCreateMemoryBuffer,
        MFCreatePresentationDescriptor, MFCreateSample, MFCreateStreamDescriptor, MFInvokeCallback,
        MFMediaType_Audio, MFMEDIASOURCE_CAN_PAUSE, MFMEDIASOURCE_CAN_SEEK,
        MFSampleExtension_Token, MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS, MF_E_SHUTDOWN,
        MF_MT_ALL_SAMPLES_INDEPENDENT, MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
        MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS,
        MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_FIXED_SIZE_SAMPLES, MF_MT_MAJOR_TYPE,
        MF_MT_SAMPLE_SIZE, MF_MT_SUBTYPE, MF_OBJECT_MEDIASOURCE, MF_OBJECT_TYPE, MF_PD_DURATION,
        MEEndOfPresentation, MEEndOfStream, MEMediaSample, MENewStream, MESourcePaused,
        MESourceSeeked, MESourceStarted, MESourceStopped, MEStreamPaused, MEStreamSeeked,
        MEStreamStarted, MEStreamStopped, MEUpdatedStream,
    };
    use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
    use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW,
        RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE,
        REG_SZ,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    /// CLSID: `{8F4B9A2E-7D61-4C5A-B3E2-1F9A0C4D8E71}`
    pub const CLSID_AURA_BYTE_STREAM_HANDLER: GUID =
        GUID::from_u128(0x8f4b9a2e_7d61_4c5a_b3e2_1f9a0c4d8e71);
    const CLSID_STR: &str = "{8F4B9A2E-7D61-4C5A-B3E2-1F9A0C4D8E71}";
    const STREAM_ID: u32 = 1;
    const CHUNK_FRAMES: usize = 4096;
    const CLASS_E_NOAGGREGATION: HRESULT = HRESULT(0x8004_0110_u32 as i32);
    const MF_E_INVALIDREQUEST: HRESULT = HRESULT(0xC00D_36B2_u32 as i32);
    const MF_E_UNSUPPORTED_TIME_FORMAT: HRESULT = HRESULT(0xC00D_36B8_u32 as i32);
    const WIN32_ERROR_FILE_NOT_FOUND: u32 = 2;

    static DLL_MODULE: AtomicI64 = AtomicI64::new(0);
    static LOCK_COUNT: AtomicU32 = AtomicU32::new(0);

    fn dec_lock_count() {
        let mut cur = LOCK_COUNT.load(Ordering::SeqCst);
        while let Err(next) = LOCK_COUNT.compare_exchange(
            cur,
            cur.saturating_sub(1),
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            cur = next;
        }
    }

    struct DllLock;

    impl DllLock {
        fn new() -> Self {
            LOCK_COUNT.fetch_add(1, Ordering::SeqCst);
            Self
        }
    }

    impl Drop for DllLock {
        fn drop(&mut self) {
            dec_lock_count();
        }
    }

    #[no_mangle]
    pub extern "system" fn DllMain(hinst: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
        if reason == 1 {
            DLL_MODULE.store(hinst.0 as isize as i64, Ordering::SeqCst);
        }
        BOOL(1)
    }

    #[no_mangle]
    pub extern "system" fn DllCanUnloadNow() -> HRESULT {
        if LOCK_COUNT.load(Ordering::SeqCst) == 0 {
            S_OK
        } else {
            S_FALSE
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn DllGetClassObject(
        rclsid: *const GUID,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT {
        if rclsid.is_null() || riid.is_null() || ppv.is_null() {
            return E_POINTER;
        }
        *ppv = ptr::null_mut();
        catch_unwind(AssertUnwindSafe(|| {
            if *rclsid != CLSID_AURA_BYTE_STREAM_HANDLER {
                return CLASS_E_CLASSNOTAVAILABLE;
            }
            let factory: IClassFactory = AuraClassFactory {
                _lock: DllLock::new(),
            }
            .into();
            factory.query(riid, ppv)
        }))
        .unwrap_or(E_FAIL)
    }

    fn wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn reg_set_sz(root: HKEY, subkey: &str, name: Option<&str>, value: &str) -> Result<()> {
        let sk = wide_nul(subkey);
        let mut hkey = HKEY::default();
        let status = RegCreateKeyExW(
            root,
            PCWSTR(sk.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if status.is_err() {
            return Err(Error::from(status));
        }
        let val_w = wide_nul(value);
        let val_bytes =
            std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2);
        let name_w = name.map(wide_nul);
        let name_ptr = name_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let r = RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(val_bytes));
        let _ = RegCloseKey(hkey);
        if r.is_err() {
            return Err(Error::from(r));
        }
        Ok(())
    }

    unsafe fn reg_set_dword(root: HKEY, subkey: &str, name: &str, val: u32) -> Result<()> {
        let sk = wide_nul(subkey);
        let mut hkey = HKEY::default();
        let status = RegCreateKeyExW(
            root,
            PCWSTR(sk.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if status.is_err() {
            return Err(Error::from(status));
        }
        let nm = wide_nul(name);
        let bytes = val.to_le_bytes();
        let r = RegSetValueExW(hkey, PCWSTR(nm.as_ptr()), 0, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);
        if r.is_err() {
            return Err(Error::from(r));
        }
        Ok(())
    }

    unsafe fn reg_delete_value_if_exists(root: HKEY, subkey: &str, name: &str) -> Result<()> {
        let sk = wide_nul(subkey);
        let mut hkey = HKEY::default();
        let st = RegOpenKeyExW(root, PCWSTR(sk.as_ptr()), 0, KEY_WRITE, &mut hkey);
        if st.0 == WIN32_ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if st.is_err() {
            return Err(Error::from(st));
        }
        let nm = wide_nul(name);
        let dr = RegDeleteValueW(hkey, PCWSTR(nm.as_ptr()));
        let _ = RegCloseKey(hkey);
        if dr.0 == 0 || dr.0 == WIN32_ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(Error::from(dr))
        }
    }

    unsafe fn current_dll_path() -> Result<String> {
        let raw = DLL_MODULE.load(Ordering::SeqCst) as isize as *mut c_void;
        let hinst = HINSTANCE(raw);
        let mut buf = vec![0u16; 1024];
        let len = GetModuleFileNameW(hinst, &mut buf) as usize;
        if len == 0 || len >= buf.len() {
            return Err(Error::from_win32());
        }
        Ok(String::from_utf16_lossy(&buf[..len]))
    }

    #[no_mangle]
    pub unsafe extern "system" fn DllRegisterServer() -> HRESULT {
        catch_unwind(AssertUnwindSafe(|| {
            let res = (|| -> Result<()> {
                let dll = current_dll_path()?;
                let clsid_key = format!("SOFTWARE\\Classes\\CLSID\\{CLSID_STR}");
                reg_set_sz(
                    HKEY_LOCAL_MACHINE,
                    &clsid_key,
                    None,
                    "AURA Lossless Audio Byte Stream Handler",
                )?;
                reg_set_sz(
                    HKEY_LOCAL_MACHINE,
                    &format!("{clsid_key}\\InprocServer32"),
                    None,
                    &dll,
                )?;
                reg_set_sz(
                    HKEY_LOCAL_MACHINE,
                    &format!("{clsid_key}\\InprocServer32"),
                    Some("ThreadingModel"),
                    "Both",
                )?;
                reg_set_sz(
                    HKEY_LOCAL_MACHINE,
                    "SOFTWARE\\Microsoft\\Windows Media Foundation\\ByteStreamHandlers\\.aura",
                    Some(CLSID_STR),
                    "AURA Lossless Audio",
                )?;
                reg_set_sz(
                    HKEY_LOCAL_MACHINE,
                    "SOFTWARE\\Microsoft\\Windows Media Foundation\\ByteStreamHandlers\\audio/x-aura",
                    Some(CLSID_STR),
                    "AURA Lossless Audio",
                )?;
                reg_set_sz(
                    HKEY_LOCAL_MACHINE,
                    "SOFTWARE\\Classes\\.aura",
                    Some("Content Type"),
                    "audio/x-aura",
                )?;
                reg_set_sz(
                    HKEY_LOCAL_MACHINE,
                    "SOFTWARE\\Classes\\.aura",
                    Some("PerceivedType"),
                    "audio",
                )?;
                // Register .aura extension inside classic Windows Media Player Legacy.
                let wmp_ext = "SOFTWARE\\Microsoft\\Multimedia\\WMPlayer\\Extensions\\.aura";
                reg_set_dword(HKEY_LOCAL_MACHINE, wmp_ext, "Permissions", 15)?;
                reg_set_dword(HKEY_LOCAL_MACHINE, wmp_ext, "Runtime", 7)?;
                reg_set_sz(HKEY_LOCAL_MACHINE, wmp_ext, Some("PerceivedType"), "audio")?;
                Ok(())
            })();
            match res {
                Ok(()) => S_OK,
                Err(e) => e.code(),
            }
        }))
        .unwrap_or(E_FAIL)
    }

    #[no_mangle]
    pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
        catch_unwind(AssertUnwindSafe(|| {
            let res = (|| -> Result<()> {
                reg_delete_value_if_exists(
                    HKEY_LOCAL_MACHINE,
                    "SOFTWARE\\Microsoft\\Windows Media Foundation\\ByteStreamHandlers\\.aura",
                    CLSID_STR,
                )?;
                reg_delete_value_if_exists(
                    HKEY_LOCAL_MACHINE,
                    "SOFTWARE\\Microsoft\\Windows Media Foundation\\ByteStreamHandlers\\audio/x-aura",
                    CLSID_STR,
                )?;
                reg_delete_value_if_exists(
                    HKEY_LOCAL_MACHINE,
                    "SOFTWARE\\Classes\\.aura\\OpenWithProgids",
                    "AURA.AudioFile",
                )?;
                for key in [
                    format!("SOFTWARE\\Classes\\CLSID\\{CLSID_STR}"),
                    "SOFTWARE\\Microsoft\\Multimedia\\WMPlayer\\Extensions\\.aura".to_string(),
                ] {
                    let w = wide_nul(&key);
                    let st = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(w.as_ptr()));
                    if st.0 != 0 && st.0 != WIN32_ERROR_FILE_NOT_FOUND {
                        return Err(Error::from(st));
                    }
                }
                Ok(())
            })();
            match res {
                Ok(()) => S_OK,
                Err(e) => e.code(),
            }
        }))
        .unwrap_or(E_FAIL)
    }

    #[implement(IClassFactory)]
    struct AuraClassFactory {
        _lock: DllLock,
    }

    impl IClassFactory_Impl for AuraClassFactory_Impl {
        fn CreateInstance(
            &self,
            punkouter: Option<&windows::core::IUnknown>,
            riid: *const GUID,
            ppvobject: *mut *mut c_void,
        ) -> Result<()> {
            if ppvobject.is_null() || riid.is_null() {
                return Err(Error::from(E_POINTER));
            }
            unsafe {
                *ppvobject = ptr::null_mut();
            }
            if punkouter.is_some() {
                return Err(Error::from(CLASS_E_NOAGGREGATION));
            }
            let handler: IMFByteStreamHandler = AuraByteStreamHandler {
                _lock: DllLock::new(),
            }
            .into();
            unsafe { handler.query(riid, ppvobject).ok() }
        }

        fn LockServer(&self, flock: BOOL) -> Result<()> {
            if flock.as_bool() {
                LOCK_COUNT.fetch_add(1, Ordering::SeqCst);
            } else {
                dec_lock_count();
            }
            Ok(())
        }
    }

    unsafe fn read_all_bytes(stream: &IMFByteStream) -> Result<Vec<u8>> {
        stream.SetCurrentPosition(0)?;
        let mut out = Vec::new();
        let mut tmp = vec![0u8; 64 * 1024];
        loop {
            let mut got = 0u32;
            stream.Read(&mut tmp, &mut got)?;
            if got == 0 {
                break;
            }
            if out.len().saturating_add(got as usize) > MAX_INPUT_BYTES {
                return Err(Error::from(E_FAIL));
            }
            out.extend_from_slice(&tmp[..got as usize]);
        }
        Ok(out)
    }

    #[implement(IMFByteStreamHandler)]
    struct AuraByteStreamHandler {
        _lock: DllLock,
    }

    impl IMFByteStreamHandler_Impl for AuraByteStreamHandler_Impl {
        fn BeginCreateObject(
            &self,
            pbytestream: Option<&IMFByteStream>,
            _pwszurl: &PCWSTR,
            _dwflags: u32,
            _pprops: Option<&IPropertyStore>,
            ppiunknowncancelcookie: *mut Option<IUnknown>,
            pcallback: Option<&IMFAsyncCallback>,
            punkstate: Option<&IUnknown>,
        ) -> Result<()> {
            if !ppiunknowncancelcookie.is_null() {
                unsafe {
                    *ppiunknowncancelcookie = None;
                }
            }
            let stream = pbytestream.ok_or_else(|| Error::from(E_INVALIDARG))?;
            let cb = pcallback.ok_or_else(|| Error::from(E_INVALIDARG))?;
            let res = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
                let raw = unsafe { read_all_bytes(stream)? };
                let decoded = decode_bytes_for_mf(&raw).map_err(|_| Error::from(E_FAIL))?;
                let source: IMFMediaSource = AuraMediaSource::new(decoded)?.into();
                let source_unk: IUnknown = source.cast()?;
                let result = unsafe { MFCreateAsyncResult(Some(&source_unk), cb, punkstate)? };
                unsafe {
                    MFInvokeCallback(&result)?;
                }
                Ok(())
            }));
            match res {
                Ok(r) => r,
                Err(_) => Err(Error::from(E_FAIL)),
            }
        }

        fn EndCreateObject(
            &self,
            presult: Option<&IMFAsyncResult>,
            pobjecttype: *mut MF_OBJECT_TYPE,
            ppobject: *mut Option<windows::core::IUnknown>,
        ) -> Result<()> {
            if pobjecttype.is_null() || ppobject.is_null() {
                return Err(Error::from(E_POINTER));
            }
            unsafe {
                *ppobject = None;
            }
            let res = presult.ok_or_else(|| Error::from(E_INVALIDARG))?;
            unsafe {
                res.GetStatus()?;
                let obj = res.GetObject()?;
                *pobjecttype = MF_OBJECT_MEDIASOURCE;
                *ppobject = Some(obj);
            }
            Ok(())
        }

        fn CancelObjectCreation(
            &self,
            _piunknowncancelcookie: Option<&windows::core::IUnknown>,
        ) -> Result<()> {
            Err(Error::from(E_NOTIMPL))
        }

        fn GetMaxNumberOfBytesRequiredForResolution(&self) -> Result<u64> {
            Ok(16)
        }
    }

    struct SourceState {
        shutdown: bool,
        started: bool,
        stream: Option<IMFMediaStream>,
        stream_state: Arc<Mutex<StreamState>>,
    }

    struct StreamState {
        shutdown: bool,
        active: bool,
        cursor_frame: u64,
        ended_sent: bool,
        queue: windows::Win32::Media::MediaFoundation::IMFMediaEventQueue,
    }

    #[implement(IMFMediaSource)]
    struct AuraMediaSource {
        _lock: DllLock,
        data: Arc<DecodedStream>,
        pd: IMFPresentationDescriptor,
        sd: IMFStreamDescriptor,
        events: windows::Win32::Media::MediaFoundation::IMFMediaEventQueue,
        state: Mutex<SourceState>,
    }

    unsafe fn build_descriptors(
        data: &DecodedStream,
    ) -> Result<(IMFPresentationDescriptor, IMFStreamDescriptor)> {
        let mt = MFCreateMediaType()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        mt.SetGUID(
            &MF_MT_SUBTYPE,
            if data.is_float {
                &MFAudioFormat_Float
            } else {
                &MFAudioFormat_PCM
            },
        )?;
        mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, data.channels as u32)?;
        mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, data.sample_rate)?;
        mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, data.bits_per_sample as u32)?;
        mt.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, data.block_align() as u32)?;
        mt.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, data.avg_bytes_per_sec())?;
        mt.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)?;
        mt.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        mt.SetUINT32(&MF_MT_SAMPLE_SIZE, data.block_align() as u32)?;

        let sd = MFCreateStreamDescriptor(STREAM_ID, &[Some(mt)])?;
        let handler = sd.GetMediaTypeHandler()?;
        let mt0 = handler.GetMediaTypeByIndex(0)?;
        handler.SetCurrentMediaType(&mt0)?;

        let pd = MFCreatePresentationDescriptor(Some(&[Some(sd.clone())]))?;
        pd.SelectStream(0)?;
        pd.SetUINT64(&MF_PD_DURATION, data.duration_hns().max(0) as u64)?;
        Ok((pd, sd))
    }

    impl AuraMediaSource {
        fn new(data: DecodedStream) -> Result<Self> {
            if data.sample_rate == 0 {
                return Err(Error::from(E_FAIL));
            }
            unsafe {
                let (pd, sd) = build_descriptors(&data)?;
                let events = MFCreateEventQueue()?;
                let stream_events = MFCreateEventQueue()?;
                let stream_state = Arc::new(Mutex::new(StreamState {
                    shutdown: false,
                    active: true,
                    cursor_frame: 0,
                    ended_sent: false,
                    queue: stream_events,
                }));
                Ok(Self {
                    _lock: DllLock::new(),
                    data: Arc::new(data),
                    pd,
                    sd,
                    events,
                    state: Mutex::new(SourceState {
                        shutdown: false,
                        started: false,
                        stream: None,
                        stream_state,
                    }),
                })
            }
        }

        fn ensure_not_shutdown(&self) -> Result<()> {
            let guard = self.state.lock().map_err(|_| Error::from(E_FAIL))?;
            if guard.shutdown {
                return Err(Error::from(MF_E_SHUTDOWN));
            }
            Ok(())
        }
    }

    impl IMFMediaEventGenerator_Impl for AuraMediaSource_Impl {
        fn GetEvent(&self, dwflags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
            unsafe { self.events.GetEvent(dwflags.0) }
        }

        fn BeginGetEvent(
            &self,
            pcallback: Option<&IMFAsyncCallback>,
            punkstate: Option<&IUnknown>,
        ) -> Result<()> {
            unsafe { self.events.BeginGetEvent(pcallback, punkstate) }
        }

        fn EndGetEvent(&self, presult: Option<&IMFAsyncResult>) -> Result<IMFMediaEvent> {
            unsafe { self.events.EndGetEvent(presult) }
        }

        fn QueueEvent(
            &self,
            met: u32,
            guidextendedtype: *const GUID,
            hrstatus: HRESULT,
            pvvalue: *const PROPVARIANT,
        ) -> Result<()> {
            unsafe { self.events.QueueEventParamVar(met, guidextendedtype, hrstatus, pvvalue) }
        }
    }

    impl IMFMediaSource_Impl for AuraMediaSource_Impl {
        fn GetCharacteristics(&self) -> Result<u32> {
            self.ensure_not_shutdown()?;
            Ok((MFMEDIASOURCE_CAN_SEEK.0 | MFMEDIASOURCE_CAN_PAUSE.0) as u32)
        }

        fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
            self.ensure_not_shutdown()?;
            unsafe { self.pd.Clone() }
        }

        fn Start(
            &self,
            _ppresentationdescriptor: Option<&IMFPresentationDescriptor>,
            pguidtimeformat: *const GUID,
            pvarstartposition: *const PROPVARIANT,
        ) -> Result<()> {
            self.ensure_not_shutdown()?;
            if self.data.sample_rate == 0 {
                return Err(Error::from(E_FAIL));
            }
            if !pguidtimeformat.is_null() && unsafe { *pguidtimeformat != GUID::zeroed() } {
                return Err(Error::from(MF_E_UNSUPPORTED_TIME_FORMAT));
            }
            let mut seek_hns: Option<i64> = None;
            if !pvarstartposition.is_null() {
                unsafe {
                    let pv = &*pvarstartposition;
                    if pv.as_raw().Anonymous.Anonymous.vt == 20 {
                        // VT_I8 (100-ns ticks)
                        let val = pv.as_raw().Anonymous.Anonymous.Anonymous.hVal;
                        if val < 0 {
                            return Err(Error::from(E_INVALIDARG));
                        }
                        seek_hns = Some(val);
                    }
                }
            }

            let (was_started, stream_obj, stream_queue, start_hns) = {
                let mut guard = self.state.lock().map_err(|_| Error::from(E_FAIL))?;
                if guard.shutdown {
                    return Err(Error::from(MF_E_SHUTDOWN));
                }
                let stream_state = guard.stream_state.clone();
                let mut ss = stream_state.lock().map_err(|_| Error::from(E_FAIL))?;
                let start_frame = if let Some(hns) = seek_hns {
                    let f = ((hns as u128 * self.data.sample_rate as u128) / 10_000_000u128) as u64;
                    f.min(self.data.total_frames)
                } else {
                    ss.cursor_frame
                };
                ss.cursor_frame = start_frame;
                ss.ended_sent = false;
                ss.active = true;
                let stream_queue = ss.queue.clone();
                let start_hns = (((start_frame as u128 * 10_000_000u128)
                    / self.data.sample_rate as u128)
                    .min(i64::MAX as u128)) as i64;
                drop(ss);

                let was_started = guard.started;
                guard.started = true;
                let stream_obj = if let Some(ref existing) = guard.stream {
                    existing.clone()
                } else {
                    let s: IMFMediaStream = AuraMediaStream {
                        _lock: DllLock::new(),
                        source: self.to_interface::<IMFMediaSource>(),
                        sd: self.sd.clone(),
                        data: self.data.clone(),
                        state: stream_state,
                    }
                    .into();
                    guard.stream = Some(s.clone());
                    s
                };
                (was_started, stream_obj, stream_queue, start_hns)
            };

            let ts_pv = PROPVARIANT::from(start_hns);
            unsafe {
                let ev_type = if was_started {
                    MEUpdatedStream.0 as u32
                } else {
                    MENewStream.0 as u32
                };
                let stream_unk: IUnknown = stream_obj.cast()?;
                self.events
                    .QueueEventParamUnk(ev_type, &GUID::zeroed(), S_OK, Some(&stream_unk))?;
                let src_ev = if was_started && seek_hns.is_some() {
                    MESourceSeeked.0 as u32
                } else {
                    MESourceStarted.0 as u32
                };
                self.events
                    .QueueEventParamVar(src_ev, &GUID::zeroed(), S_OK, &ts_pv)?;
                let str_ev = if was_started && seek_hns.is_some() {
                    MEStreamSeeked.0 as u32
                } else {
                    MEStreamStarted.0 as u32
                };
                stream_queue
                    .QueueEventParamVar(str_ev, &GUID::zeroed(), S_OK, &ts_pv)?;
            }
            Ok(())
        }

        fn Stop(&self) -> Result<()> {
            self.ensure_not_shutdown()?;
            let stream_queue = {
                let guard = self.state.lock().map_err(|_| Error::from(E_FAIL))?;
                if guard.shutdown {
                    return Err(Error::from(MF_E_SHUTDOWN));
                }
                let mut ss = guard.stream_state.lock().map_err(|_| Error::from(E_FAIL))?;
                ss.active = false;
                ss.cursor_frame = 0;
                ss.ended_sent = false;
                ss.queue.clone()
            };
            unsafe {
                stream_queue.QueueEventParamVar(
                    MEStreamStopped.0 as u32,
                    &GUID::zeroed(),
                    S_OK,
                    ptr::null(),
                )?;
                self.events.QueueEventParamVar(
                    MESourceStopped.0 as u32,
                    &GUID::zeroed(),
                    S_OK,
                    ptr::null(),
                )?;
            }
            Ok(())
        }

        fn Pause(&self) -> Result<()> {
            self.ensure_not_shutdown()?;
            let stream_queue = {
                let guard = self.state.lock().map_err(|_| Error::from(E_FAIL))?;
                if guard.shutdown {
                    return Err(Error::from(MF_E_SHUTDOWN));
                }
                let mut ss = guard.stream_state.lock().map_err(|_| Error::from(E_FAIL))?;
                ss.active = false;
                ss.queue.clone()
            };
            unsafe {
                stream_queue.QueueEventParamVar(
                    MEStreamPaused.0 as u32,
                    &GUID::zeroed(),
                    S_OK,
                    ptr::null(),
                )?;
                self.events.QueueEventParamVar(
                    MESourcePaused.0 as u32,
                    &GUID::zeroed(),
                    S_OK,
                    ptr::null(),
                )?;
            }
            Ok(())
        }

        fn Shutdown(&self) -> Result<()> {
            let (dropped_stream, stream_queue) = {
                let mut guard = self.state.lock().map_err(|_| Error::from(E_FAIL))?;
                guard.shutdown = true;
                let dropped_stream = guard.stream.take();
                let mut ss = guard.stream_state.lock().map_err(|_| Error::from(E_FAIL))?;
                ss.shutdown = true;
                ss.active = false;
                (dropped_stream, ss.queue.clone())
            };
            unsafe {
                let _ = stream_queue.Shutdown();
                let _ = self.events.Shutdown();
            }
            drop(dropped_stream);
            Ok(())
        }
    }

    #[implement(IMFMediaStream)]
    struct AuraMediaStream {
        _lock: DllLock,
        source: IMFMediaSource,
        sd: IMFStreamDescriptor,
        data: Arc<DecodedStream>,
        state: Arc<Mutex<StreamState>>,
    }

    impl IMFMediaEventGenerator_Impl for AuraMediaStream_Impl {
        fn GetEvent(&self, dwflags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
            let q = self.state.lock().map_err(|_| Error::from(E_FAIL))?.queue.clone();
            unsafe { q.GetEvent(dwflags.0) }
        }

        fn BeginGetEvent(
            &self,
            pcallback: Option<&IMFAsyncCallback>,
            punkstate: Option<&IUnknown>,
        ) -> Result<()> {
            let q = self.state.lock().map_err(|_| Error::from(E_FAIL))?.queue.clone();
            unsafe { q.BeginGetEvent(pcallback, punkstate) }
        }

        fn EndGetEvent(&self, presult: Option<&IMFAsyncResult>) -> Result<IMFMediaEvent> {
            let q = self.state.lock().map_err(|_| Error::from(E_FAIL))?.queue.clone();
            unsafe { q.EndGetEvent(presult) }
        }

        fn QueueEvent(
            &self,
            met: u32,
            guidextendedtype: *const GUID,
            hrstatus: HRESULT,
            pvvalue: *const PROPVARIANT,
        ) -> Result<()> {
            let q = self.state.lock().map_err(|_| Error::from(E_FAIL))?.queue.clone();
            unsafe { q.QueueEventParamVar(met, guidextendedtype, hrstatus, pvvalue) }
        }
    }

    impl IMFMediaStream_Impl for AuraMediaStream_Impl {
        fn GetMediaSource(&self) -> Result<IMFMediaSource> {
            let ss = self.state.lock().map_err(|_| Error::from(E_FAIL))?;
            if ss.shutdown {
                return Err(Error::from(MF_E_SHUTDOWN));
            }
            Ok(self.source.clone())
        }

        fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
            Ok(self.sd.clone())
        }

        fn RequestSample(&self, ptoken: Option<&IUnknown>) -> Result<()> {
            if self.data.sample_rate == 0 {
                return Err(Error::from(E_FAIL));
            }
            let sample_info = {
                let mut ss = self.state.lock().map_err(|_| Error::from(E_FAIL))?;
                if ss.shutdown {
                    return Err(Error::from(MF_E_SHUTDOWN));
                }
                if !ss.active {
                    return Err(Error::from(MF_E_INVALIDREQUEST));
                }
                let q = ss.queue.clone();
                if ss.cursor_frame >= self.data.total_frames {
                    let send_eos = !ss.ended_sent;
                    ss.ended_sent = true;
                    (q, None, send_eos)
                } else {
                    let start_f = ss.cursor_frame;
                    let count = (self.data.total_frames - start_f).min(CHUNK_FRAMES as u64) as usize;
                    ss.cursor_frame += count as u64;
                    (q, Some((start_f, count)), false)
                }
            };

            let (queue, chunk, send_eos) = sample_info;
            let Some((start_f, count)) = chunk else {
                if send_eos {
                    unsafe {
                        queue.QueueEventParamVar(
                            MEEndOfStream.0 as u32,
                            &GUID::zeroed(),
                            S_OK,
                            ptr::null(),
                        )?;
                        let _ = self.source.QueueEvent(
                            MEEndOfPresentation.0 as u32,
                            &GUID::zeroed(),
                            S_OK,
                            ptr::null(),
                        );
                    }
                }
                return Ok(());
            };

            let fb = self.data.frame_bytes();
            let byte_off = (start_f as usize)
                .checked_mul(fb)
                .ok_or_else(|| Error::from(E_FAIL))?;
            let byte_len = count.checked_mul(fb).ok_or_else(|| Error::from(E_FAIL))?;
            let end_off = byte_off
                .checked_add(byte_len)
                .ok_or_else(|| Error::from(E_FAIL))?;
            let slice = self
                .data
                .interleaved_bytes
                .get(byte_off..end_off)
                .ok_or_else(|| Error::from(E_FAIL))?;
            let ts_hns = (((start_f as u128 * 10_000_000u128) / self.data.sample_rate as u128)
                .min(i64::MAX as u128)) as i64;
            let dur_hns = (((count as u128 * 10_000_000u128) / self.data.sample_rate as u128)
                .min(i64::MAX as u128)) as i64;

            unsafe {
                let sample = MFCreateSample()?;
                let buf = MFCreateMemoryBuffer(byte_len as u32)?;
                let mut dst_ptr = ptr::null_mut();
                buf.Lock(&mut dst_ptr, None, None)?;
                ptr::copy_nonoverlapping(slice.as_ptr(), dst_ptr, byte_len);
                buf.Unlock()?;
                buf.SetCurrentLength(byte_len as u32)?;
                sample.AddBuffer(&buf)?;
                sample.SetSampleTime(ts_hns)?;
                sample.SetSampleDuration(dur_hns)?;
                if let Some(tok) = ptoken {
                    sample.SetUnknown(&MFSampleExtension_Token, tok)?;
                }
                let sample_unk: IUnknown = sample.cast()?;
                queue.QueueEventParamUnk(
                    MEMediaSample.0 as u32,
                    &GUID::zeroed(),
                    S_OK,
                    Some(&sample_unk),
                )?;
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
pub fn non_windows_stub() {}
