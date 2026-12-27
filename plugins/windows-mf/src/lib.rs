//! Windows Media Foundation COM plugin (`aura_mf.dll`) enabling Windows Media Player Legacy
//! (`wmplayer.exe`) and Win32 Media Foundation applications to natively decode & play `.aura` files.

#[cfg(windows)]
pub mod decoder;

#[cfg(windows)]
mod win_impl {
    use crate::decoder::{decode_bytes_for_mf, DecodedStream, MAX_INPUT_BYTES};
    use std::ffi::c_void;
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
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    /// CLSID: `{8F4B9A2E-7D61-4C5A-B3E2-1F9A0C4D8E71}`
    pub const CLSID_AURA_BYTE_STREAM_HANDLER: GUID =
        GUID::from_u128(0x8f4b9a2e_7d61_4c5a_b3e2_1f9a0c4d8e71);
    const CLSID_STR: &str = "{8F4B9A2E-7D61-4C5A-B3E2-1F9A0C4D8E71}";
    const STREAM_ID: u32 = 1;
    const CHUNK_FRAMES: usize = 4096;

    static DLL_MODULE: AtomicI64 = AtomicI64::new(0);
    static LOCK_COUNT: AtomicU32 = AtomicU32::new(0);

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
        if *rclsid != CLSID_AURA_BYTE_STREAM_HANDLER {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = AuraClassFactory.into();
        factory.query(riid, ppv)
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

    unsafe fn current_dll_path() -> Result<String> {
        let raw = DLL_MODULE.load(Ordering::SeqCst) as isize as *mut c_void;
        let hinst = HINSTANCE(raw);
        let mut buf = vec![0u16; 1024];
        let len = GetModuleFileNameW(hinst, &mut buf) as usize;
        if len == 0 {
            return Err(Error::from_win32());
        }
        Ok(String::from_utf16_lossy(&buf[..len]))
    }

    #[no_mangle]
    pub unsafe extern "system" fn DllRegisterServer() -> HRESULT {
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
    }

    #[no_mangle]
    pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
        for key in [
            format!("SOFTWARE\\Classes\\CLSID\\{CLSID_STR}"),
            "SOFTWARE\\Microsoft\\Windows Media Foundation\\ByteStreamHandlers\\.aura".to_string(),
            "SOFTWARE\\Microsoft\\Windows Media Foundation\\ByteStreamHandlers\\audio/x-aura"
                .to_string(),
            "SOFTWARE\\Microsoft\\Multimedia\\WMPlayer\\Extensions\\.aura".to_string(),
        ] {
            let w = wide_nul(&key);
            let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(w.as_ptr()));
        }
        S_OK
    }

    #[implement(IClassFactory)]
    struct AuraClassFactory;

    impl IClassFactory_Impl for AuraClassFactory_Impl {
        fn CreateInstance(
            &self,
            punkouter: Option<&windows::core::IUnknown>,
            riid: *const GUID,
            ppvobject: *mut *mut c_void,
        ) -> Result<()> {
            if punkouter.is_some() {
                return Err(Error::from(E_FAIL));
            }
            if riid.is_null() || ppvobject.is_null() {
                return Err(Error::from(E_POINTER));
            }
            let handler: IMFByteStreamHandler = AuraByteStreamHandler.into();
            unsafe { handler.query(riid, ppvobject).ok() }
        }

        fn LockServer(&self, flock: BOOL) -> Result<()> {
            if flock.as_bool() {
                LOCK_COUNT.fetch_add(1, Ordering::SeqCst);
            } else {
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
            Ok(())
        }
    }

    unsafe fn read_all_bytes(stream: &IMFByteStream) -> Result<Vec<u8>> {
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
    struct AuraByteStreamHandler;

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
            let raw = unsafe { read_all_bytes(stream)? };
            let decoded = decode_bytes_for_mf(&raw).map_err(|_| Error::from(E_FAIL))?;
            let source: IMFMediaSource = AuraMediaSource::new(decoded)?.into();
            let source_unk: IUnknown = source.cast()?;
            let result = unsafe { MFCreateAsyncResult(Some(&source_unk), cb, punkstate)? };
            unsafe {
                MFInvokeCallback(&result)?;
            }
            Ok(())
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
        pd.SetUINT64(&MF_PD_DURATION, data.duration_hns() as u64)?;
        Ok((pd, sd))
    }

    impl AuraMediaSource {
        fn new(data: DecodedStream) -> Result<Self> {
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
            if self.state.lock().unwrap().shutdown {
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
            _pguidtimeformat: *const GUID,
            pvarstartposition: *const PROPVARIANT,
        ) -> Result<()> {
            self.ensure_not_shutdown()?;
            let mut seek_hns: Option<i64> = None;
            if !pvarstartposition.is_null() {
                unsafe {
                    let pv = &*pvarstartposition;
                    if pv.as_raw().Anonymous.Anonymous.vt == 20 {
                        // VT_I8 (100-ns ticks)
                        seek_hns = Some(pv.as_raw().Anonymous.Anonymous.Anonymous.hVal);
                    }
                }
            }

            let mut guard = self.state.lock().unwrap();
            let stream_state = guard.stream_state.clone();
            let mut ss = stream_state.lock().unwrap();
            let start_frame = if let Some(hns) = seek_hns {
                let f = ((hns.max(0) as u128 * self.data.sample_rate as u128) / 10_000_000u128)
                    as u64;
                f.min(self.data.total_frames)
            } else {
                ss.cursor_frame
            };
            ss.cursor_frame = start_frame;
            ss.ended_sent = false;
            ss.active = true;

            let was_started = guard.started;
            guard.started = true;
            let stream_obj = if let Some(ref existing) = guard.stream {
                existing.clone()
            } else {
                let s: IMFMediaStream = AuraMediaStream {
                    source: self.to_interface::<IMFMediaSource>(),
                    sd: self.sd.clone(),
                    data: self.data.clone(),
                    state: stream_state.clone(),
                }
                .into();
                guard.stream = Some(s.clone());
                s
            };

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
                    .QueueEventParamVar(src_ev, &GUID::zeroed(), S_OK, ptr::null())?;
                let str_ev = if was_started && seek_hns.is_some() {
                    MEStreamSeeked.0 as u32
                } else {
                    MEStreamStarted.0 as u32
                };
                ss.queue
                    .QueueEventParamVar(str_ev, &GUID::zeroed(), S_OK, ptr::null())?;
            }
            Ok(())
        }

        fn Stop(&self) -> Result<()> {
            self.ensure_not_shutdown()?;
            let guard = self.state.lock().unwrap();
            let mut ss = guard.stream_state.lock().unwrap();
            ss.active = false;
            ss.cursor_frame = 0;
            ss.ended_sent = false;
            unsafe {
                ss.queue.QueueEventParamVar(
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
            let guard = self.state.lock().unwrap();
            let mut ss = guard.stream_state.lock().unwrap();
            ss.active = false;
            unsafe {
                ss.queue.QueueEventParamVar(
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
            let mut guard = self.state.lock().unwrap();
            guard.shutdown = true;
            guard.stream = None;
            let mut ss = guard.stream_state.lock().unwrap();
            ss.shutdown = true;
            ss.active = false;
            unsafe {
                let _ = ss.queue.Shutdown();
                let _ = self.events.Shutdown();
            }
            Ok(())
        }
    }

    #[implement(IMFMediaStream)]
    struct AuraMediaStream {
        source: IMFMediaSource,
        sd: IMFStreamDescriptor,
        data: Arc<DecodedStream>,
        state: Arc<Mutex<StreamState>>,
    }

    impl IMFMediaEventGenerator_Impl for AuraMediaStream_Impl {
        fn GetEvent(&self, dwflags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
            let q = self.state.lock().unwrap().queue.clone();
            unsafe { q.GetEvent(dwflags.0) }
        }

        fn BeginGetEvent(
            &self,
            pcallback: Option<&IMFAsyncCallback>,
            punkstate: Option<&IUnknown>,
        ) -> Result<()> {
            let q = self.state.lock().unwrap().queue.clone();
            unsafe { q.BeginGetEvent(pcallback, punkstate) }
        }

        fn EndGetEvent(&self, presult: Option<&IMFAsyncResult>) -> Result<IMFMediaEvent> {
            let q = self.state.lock().unwrap().queue.clone();
            unsafe { q.EndGetEvent(presult) }
        }

        fn QueueEvent(
            &self,
            met: u32,
            guidextendedtype: *const GUID,
            hrstatus: HRESULT,
            pvvalue: *const PROPVARIANT,
        ) -> Result<()> {
            let q = self.state.lock().unwrap().queue.clone();
            unsafe { q.QueueEventParamVar(met, guidextendedtype, hrstatus, pvvalue) }
        }
    }

    impl IMFMediaStream_Impl for AuraMediaStream_Impl {
        fn GetMediaSource(&self) -> Result<IMFMediaSource> {
            Ok(self.source.clone())
        }

        fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
            Ok(self.sd.clone())
        }

        fn RequestSample(&self, ptoken: Option<&IUnknown>) -> Result<()> {
            let mut ss = self.state.lock().unwrap();
            if ss.shutdown {
                return Err(Error::from(MF_E_SHUTDOWN));
            }
            if ss.cursor_frame >= self.data.total_frames {
                if !ss.ended_sent {
                    ss.ended_sent = true;
                    unsafe {
                        ss.queue.QueueEventParamVar(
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
            }

            let start_f = ss.cursor_frame;
            let count = (self.data.total_frames - start_f).min(CHUNK_FRAMES as u64) as usize;
            let fb = self.data.frame_bytes();
            let byte_off = start_f as usize * fb;
            let byte_len = count * fb;
            let slice = &self.data.interleaved_bytes[byte_off..byte_off + byte_len];
            let ts_hns =
                ((start_f as u128 * 10_000_000u128) / self.data.sample_rate as u128) as i64;
            let dur_hns =
                ((count as u128 * 10_000_000u128) / self.data.sample_rate as u128) as i64;
            ss.cursor_frame += count as u64;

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
                ss.queue.QueueEventParamUnk(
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
