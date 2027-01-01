//! Direct native Tier 9 Halt and native OS-unlock completion entrypoints.
//!
//! These bypass Dart/Flutter entirely so `ACTION_TIER9_HALT` (Android foreground service) and
//! App Intents / Control Center / Action Button (iOS) stop remote control even while the
//! Flutter engine is backgrounded or detached.

#[cfg(target_os = "android")]
use std::ffi::c_void;

/// Engages the local Tier 9 Halt latch. Requires neither local unlock nor OTP.
pub(crate) fn trigger_local_halt_from_native() {
    if let Some(node) = crate::api::current_node_sync() {
        let _ = node.trigger_local_halt_core();
    }
}

/// Completes an OS-authenticated unlock from a one-time challenge unwrapped by native
/// Keystore (`BiometricPrompt.CryptoObject`) or Keychain (`LAContext`).
pub(crate) fn complete_local_unlock_from_native(token: &str) -> u8 {
    let Some(node) = crate::api::current_node_sync() else {
        return 0;
    };
    match node.complete_local_unlock_from_native(token) {
        Ok(_) => 1,
        Err(_) => 0,
    }
}

/// iOS / generic C ABI: trigger local Tier 9 Halt without waking Flutter.
#[unsafe(no_mangle)]
pub extern "C" fn ofo_trigger_local_halt() {
    trigger_local_halt_from_native();
}

/// iOS / generic C ABI: complete a native-unwrapped local unlock challenge.
///
/// `token_ptr`/`token_len` must reference a UTF-8 hex challenge that was rotated by
/// `local_auth_begin`. Returns `1` on success, `0` on failure. The caller must wipe its copy.
///
/// # Safety
/// `token_ptr` must be valid for reads of `token_len` bytes for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofo_complete_local_unlock(token_ptr: *const u8, token_len: usize) -> u8 {
    if token_ptr.is_null() || token_len == 0 || token_len > 128 {
        return 0;
    }
    // SAFETY: caller contract documented above; bounded to 128 bytes.
    let bytes = unsafe { std::slice::from_raw_parts(token_ptr, token_len) };
    let Ok(token) = std::str::from_utf8(bytes) else {
        return 0;
    };
    complete_local_unlock_from_native(token)
}

/// Android JNI: `OfoNodeForegroundService.nativeTriggerLocalHalt()` (static, no arguments).
///
/// Exported from `libofo_ffi.so` with the exact JNI symbol name so Kotlin can invoke it from
/// `ACTION_TIER9_HALT` without a Flutter engine attached.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_ofo_ofo_1ozi_OfoNodeForegroundService_nativeTriggerLocalHalt(
    _env: *mut c_void,
    _class: *mut c_void,
) {
    trigger_local_halt_from_native();
}

#[cfg(all(target_os = "android", feature = "voice-sherpa"))]
static ANDROID_CONTEXT_INITIALIZED: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

/// Android JNI: `OfoNodeForegroundService.nativeInitAndroidContext(context: Context)`.
///
/// Registers `JavaVM` and a process-lifetime global reference to the Android `Application`
/// `Context` with `ndk-context` once so `cpal`'s AAudio backend can open microphone streams
/// outside `cargo-apk`.
#[cfg(all(target_os = "android", feature = "voice-sherpa"))]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_ofo_ofo_1ozi_OfoNodeForegroundService_nativeInitAndroidContext<
    'local,
>(
    mut env: jni::EnvUnowned<'local>,
    _class: jni::objects::JClass<'local>,
    context: jni::objects::JObject<'local>,
) {
    use jni::errors::ThrowRuntimeExAndDefault;

    env.with_env(|env| -> jni::errors::Result<()> {
        if context.as_raw().is_null() {
            return Ok(());
        }
        let Ok(mut initialized) = ANDROID_CONTEXT_INITIALIZED.lock() else {
            return Ok(());
        };
        if *initialized {
            return Ok(());
        }
        let vm = env.get_java_vm()?;
        let global_context = env.new_global_ref(context)?;
        // SAFETY: `vm.get_raw()` and `global_context.into_raw()` are valid non-null JNI pointers,
        // the global reference is intentionally retained for the process lifetime, and
        // `ANDROID_CONTEXT_INITIALIZED` guarantees single initialization.
        unsafe {
            ndk_context::initialize_android_context(
                vm.get_raw().cast::<c_void>(),
                global_context.into_raw().cast::<c_void>(),
            );
        }
        *initialized = true;
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

#[cfg(all(target_os = "android", not(feature = "voice-sherpa")))]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_ofo_ofo_1ozi_OfoNodeForegroundService_nativeInitAndroidContext(
    _env: *mut c_void,
    _class: *mut c_void,
    _context: *mut c_void,
) {
}

/// Android JNI: `OfoLocalAuth.nativeCompleteLocalUnlock(tokenHex: ByteArray): Boolean`.
///
/// Takes the unwrapped challenge as UTF-8 hex bytes so the JVM and Rust both wipe their copies.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_ofo_ofo_1ozi_OfoLocalAuth_nativeCompleteLocalUnlock<'local>(
    mut env: jni::EnvUnowned<'local>,
    _class: jni::objects::JClass<'local>,
    token: jni::objects::JByteArray<'local>,
) -> jni::sys::jboolean {
    use jni::errors::ThrowRuntimeExAndDefault;

    env.with_env(|env| -> jni::errors::Result<jni::sys::jboolean> {
        let mut bytes = env.convert_byte_array(&token)?;
        let result = match std::str::from_utf8(&bytes) {
            Ok(token) => complete_local_unlock_from_native(token),
            Err(_) => 0,
        };
        zeroize::Zeroize::zeroize(&mut bytes);
        Ok(result != 0)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// iOS / Swift `NWBrowser` discovery injection (bypasses the multicast entitlement).
///
/// `addr_utf8` is `"IP:PORT"`; `label_utf8` is an ephemeral mDNS service label. Returns `1` on
/// success, `0` on failure.
///
/// # Safety
/// Both pointers must be valid for reads of their respective lengths for the call duration.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofo_inject_discovered_endpoint(
    addr_ptr: *const u8,
    addr_len: usize,
    label_ptr: *const u8,
    label_len: usize,
    pairing_open: u8,
) -> u8 {
    if addr_ptr.is_null()
        || addr_len == 0
        || addr_len > 256
        || label_ptr.is_null()
        || label_len > 256
    {
        return 0;
    }
    // SAFETY: caller contract documented above.
    let addr_bytes = unsafe { std::slice::from_raw_parts(addr_ptr, addr_len) };
    // SAFETY: caller contract documented above.
    let label_bytes = if label_len == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(label_ptr, label_len) }
    };
    let (Ok(addr), Ok(label)) = (
        std::str::from_utf8(addr_bytes),
        std::str::from_utf8(label_bytes),
    ) else {
        return 0;
    };
    let Some(node) = crate::api::current_node_sync() else {
        return 0;
    };
    match node.inject_discovered_endpoint(addr, label, pairing_open != 0) {
        Ok(()) => 1,
        Err(_) => 0,
    }
}

/// Callback type for generic/iOS C ABI secret enveloping (`wrap` and `unwrap`).
///
/// Writes up to `out_cap` bytes into `out_ptr`, sets `*out_len`, and returns `1` on success
/// (or `0` on failure / insufficient buffer capacity).
pub type EnvelopeCallbackFn = unsafe extern "C" fn(
    user_data: *mut std::ffi::c_void,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> u8;

struct CallbackSecretEnvelope {
    user_data: usize,
    wrap_fn: EnvelopeCallbackFn,
    unwrap_fn: EnvelopeCallbackFn,
}

// SAFETY: caller guarantees the registered callbacks and `user_data` are thread-safe for the
// lifetime of the process (e.g. Swift static Keychain helper with `user_data = null`).
unsafe impl Send for CallbackSecretEnvelope {}
unsafe impl Sync for CallbackSecretEnvelope {}

impl crate::otp::SecretEnvelope for CallbackSecretEnvelope {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![0u8; plaintext.len().saturating_add(64)];
        let mut out_len = 0usize;
        // SAFETY: `out` is writable for `out.len()` bytes and `out_len` is valid.
        let ok = unsafe {
            (self.wrap_fn)(
                self.user_data as *mut std::ffi::c_void,
                plaintext.as_ptr(),
                plaintext.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut out_len,
            )
        };
        if ok == 0 || out_len > out.len() {
            return Err("native secret envelope wrap failed".to_owned());
        }
        out.truncate(out_len);
        Ok(out)
    }

    fn unwrap(&self, ciphertext: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
        let mut out = zeroize::Zeroizing::new(vec![0u8; ciphertext.len()]);
        let mut out_len = 0usize;
        // SAFETY: `out` is writable for `out.len()` bytes and `out_len` is valid.
        let ok = unsafe {
            (self.unwrap_fn)(
                self.user_data as *mut std::ffi::c_void,
                ciphertext.as_ptr(),
                ciphertext.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut out_len,
            )
        };
        if ok == 0 || out_len > out.len() {
            return Err("native secret envelope unwrap failed".to_owned());
        }
        out.truncate(out_len);
        Ok(out)
    }
}

/// iOS / generic C ABI: registers the OS-native secret envelope (`Keychain` / `CryptoKit` / etc.)
/// before `start_node` is called. First provider wins. Returns `1` if registered, `0` otherwise.
#[unsafe(no_mangle)]
pub extern "C" fn ofo_register_secret_envelope(
    user_data: *mut std::ffi::c_void,
    wrap_fn: Option<EnvelopeCallbackFn>,
    unwrap_fn: Option<EnvelopeCallbackFn>,
) -> u8 {
    let (Some(wrap_fn), Some(unwrap_fn)) = (wrap_fn, unwrap_fn) else {
        return 0;
    };
    let env = std::sync::Arc::new(CallbackSecretEnvelope {
        user_data: user_data as usize,
        wrap_fn,
        unwrap_fn,
    });
    u8::from(ofo_keyring::register_process_envelope(env))
}

#[cfg(target_os = "android")]
struct JniKeystoreEnvelope {
    vm: jni::JavaVM,
    target: jni::objects::Global<jni::objects::JObject<'static>>,
}

#[cfg(target_os = "android")]
impl JniKeystoreEnvelope {
    fn invoke(&self, method: &jni::strings::JNIStr, input: &[u8]) -> Result<Vec<u8>, String> {
        self.vm
            .attach_current_thread(|env| -> jni::errors::Result<Vec<u8>> {
                let j_in = env.byte_array_from_slice(input)?;
                let ret = env.call_method(
                    &self.target,
                    method,
                    jni::jni_sig!("([B)[B"),
                    &[jni::objects::JValue::Object(&j_in)],
                )?;
                let obj = ret.l()?;
                let arr: jni::objects::JByteArray<'_> =
                    env.cast_local::<jni::objects::JByteArray>(obj)?;
                env.convert_byte_array(&arr)
            })
            .map_err(|e| format!("Android Keystore {method} failed: {e}"))
    }
}

#[cfg(target_os = "android")]
impl crate::otp::SecretEnvelope for JniKeystoreEnvelope {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        self.invoke(jni::jni_str!("wrap"), plaintext)
    }

    fn unwrap(&self, ciphertext: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
        Ok(zeroize::Zeroizing::new(
            self.invoke(jni::jni_str!("unwrap"), ciphertext)?,
        ))
    }
}

/// Android JNI: `OfoOziKeystoreEnvelope.nativeRegisterEnvelope()`.
///
/// Registers `OfoOziKeystoreEnvelope` (AES-256-GCM in `AndroidKeyStore`) as Rust's
/// `SecretEnvelope` provider before `startNode` opens `SecretStore`.
static DEVICE_RING_HOOK: std::sync::OnceLock<std::sync::Arc<dyn ofo_target::DeviceRingHook>> =
    std::sync::OnceLock::new();

pub(crate) fn device_ring_hook() -> Option<std::sync::Arc<dyn ofo_target::DeviceRingHook>> {
    DEVICE_RING_HOOK.get().cloned()
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) fn register_device_ring_hook(
    hook: std::sync::Arc<dyn ofo_target::DeviceRingHook>,
) -> bool {
    DEVICE_RING_HOOK.set(hook).is_ok()
}

static AUDIO_MEDIA_HOOK: std::sync::OnceLock<std::sync::Arc<dyn ofo_target::AudioMediaHook>> =
    std::sync::OnceLock::new();

pub(crate) fn audio_media_hook() -> Option<std::sync::Arc<dyn ofo_target::AudioMediaHook>> {
    AUDIO_MEDIA_HOOK.get().cloned()
}

#[cfg(target_os = "android")]
pub(crate) fn register_audio_media_hook(
    hook: std::sync::Arc<dyn ofo_target::AudioMediaHook>,
) -> bool {
    AUDIO_MEDIA_HOOK.set(hook).is_ok()
}

#[cfg(target_os = "android")]
struct JniAudioMediaController {
    vm: jni::JavaVM,
    target: jni::objects::Global<jni::objects::JObject<'static>>,
}

#[cfg(target_os = "android")]
impl ofo_target::AudioMediaHook for JniAudioMediaController {
    fn set_muted(&self, muted: bool) -> Result<(), String> {
        let ok = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<bool> {
                let ret = env.call_method(
                    &self.target,
                    jni::jni_str!("setMuted"),
                    jni::jni_sig!("(Z)Z"),
                    &[jni::objects::JValue::Bool(muted)],
                )?;
                ret.z()
            })
            .map_err(|e| format!("Android audio.mute failed: {e}"))?;
        if ok {
            Ok(())
        } else {
            Err("Android could not change mute state.".to_owned())
        }
    }

    fn set_volume_percent(&self, percent: u32) -> Result<(), String> {
        let ok = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<bool> {
                let ret = env.call_method(
                    &self.target,
                    jni::jni_str!("setVolumePercent"),
                    jni::jni_sig!("(I)Z"),
                    &[jni::objects::JValue::Int(percent.clamp(0, 100) as i32)],
                )?;
                ret.z()
            })
            .map_err(|e| format!("Android audio.volume_set failed: {e}"))?;
        if ok {
            Ok(())
        } else {
            Err("Android could not set volume.".to_owned())
        }
    }

    fn step_volume_percent(&self, delta: i32) -> Result<(), String> {
        let ok = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<bool> {
                let ret = env.call_method(
                    &self.target,
                    jni::jni_str!("stepVolumePercent"),
                    jni::jni_sig!("(I)Z"),
                    &[jni::objects::JValue::Int(delta.clamp(-100, 100))],
                )?;
                ret.z()
            })
            .map_err(|e| format!("Android audio.volume_step failed: {e}"))?;
        if ok {
            Ok(())
        } else {
            Err("Android could not adjust volume.".to_owned())
        }
    }

    fn media_action(&self, action: &str) -> Result<(), String> {
        let ok = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<bool> {
                let j_action = env.new_string(action)?;
                let ret = env.call_method(
                    &self.target,
                    jni::jni_str!("mediaAction"),
                    jni::jni_sig!("(Ljava/lang/String;)Z"),
                    &[jni::objects::JValue::Object(&j_action)],
                )?;
                ret.z()
            })
            .map_err(|e| format!("Android media.{action} failed: {e}"))?;
        if ok {
            Ok(())
        } else {
            Err(format!(
                "Android could not dispatch media action `{action}`."
            ))
        }
    }
}

/// Android JNI: `OfoAudioMedia.nativeRegisterAudioMedia(): Boolean`.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_ofo_ofo_1ozi_OfoAudioMedia_nativeRegisterAudioMedia<'local>(
    mut env: jni::EnvUnowned<'local>,
    thiz: jni::objects::JObject<'local>,
) -> jni::sys::jboolean {
    use jni::errors::ThrowRuntimeExAndDefault;

    env.with_env(|env| -> jni::errors::Result<jni::sys::jboolean> {
        if thiz.as_raw().is_null() {
            return Ok(false);
        }
        let vm = env.get_java_vm()?;
        let target = env.new_global_ref(thiz)?;
        Ok(register_audio_media_hook(std::sync::Arc::new(
            JniAudioMediaController { vm, target },
        )))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[cfg(target_os = "android")]
struct JniDeviceRinger {
    vm: jni::JavaVM,
    target: jni::objects::Global<jni::objects::JObject<'static>>,
}

#[cfg(target_os = "android")]
impl ofo_target::DeviceRingHook for JniDeviceRinger {
    fn start_ring(&self, duration_secs: u32) -> Result<(), String> {
        let arg_secs =
            if i64::from(duration_secs) == ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL {
                ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL as i32
            } else {
                duration_secs.clamp(
                    ofo_catalog::constants::DEVICE_RING_MIN_SECS as u32,
                    ofo_catalog::constants::DEVICE_RING_MAX_SECS as u32,
                ) as i32
            };
        let ok = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<bool> {
                let ret = env.call_method(
                    &self.target,
                    jni::jni_str!("start"),
                    jni::jni_sig!("(I)Z"),
                    &[jni::objects::JValue::Int(arg_secs)],
                )?;
                ret.z()
            })
            .map_err(|e| format!("Android device.ring start failed: {e}"))?;
        if ok {
            Ok(())
        } else {
            Err("Android device.ring could not start alarm playback.".to_owned())
        }
    }

    fn stop_ring(&self) {
        let _ = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<()> {
                env.call_method(
                    &self.target,
                    jni::jni_str!("stop"),
                    jni::jni_sig!("()V"),
                    &[],
                )?;
                Ok(())
            });
    }
}

/// Android JNI: `OfoDeviceRinger.nativeRegisterRinger(): Boolean`.
///
/// Registers `OfoDeviceRinger` (`USAGE_ALARM` playback) as Rust's `DeviceRingHook` provider
/// so incoming `device.ring` Actions work even while the Flutter UI is backgrounded.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_ofo_ofo_1ozi_OfoDeviceRinger_nativeRegisterRinger<'local>(
    mut env: jni::EnvUnowned<'local>,
    thiz: jni::objects::JObject<'local>,
) -> jni::sys::jboolean {
    use jni::errors::ThrowRuntimeExAndDefault;

    env.with_env(|env| -> jni::errors::Result<jni::sys::jboolean> {
        if thiz.as_raw().is_null() {
            return Ok(false);
        }
        let vm = env.get_java_vm()?;
        let target = env.new_global_ref(thiz)?;
        Ok(register_device_ring_hook(std::sync::Arc::new(
            JniDeviceRinger { vm, target },
        )))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[cfg(target_os = "ios")]
struct CDeviceRinger {
    start_fn: extern "C" fn(u32) -> u8,
    stop_fn: extern "C" fn(),
}

#[cfg(target_os = "ios")]
impl ofo_target::DeviceRingHook for CDeviceRinger {
    fn start_ring(&self, duration_secs: u32) -> Result<(), String> {
        // iOS uses synthesized WAV playback, so `"ring finish"` (`0`) uses the default duration.
        let secs =
            if i64::from(duration_secs) == ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL {
                ofo_catalog::constants::DEVICE_RING_DEFAULT_SECS as u32
            } else {
                duration_secs.clamp(
                    ofo_catalog::constants::DEVICE_RING_MIN_SECS as u32,
                    ofo_catalog::constants::DEVICE_RING_MAX_SECS as u32,
                )
            };
        if (self.start_fn)(secs) != 0 {
            Ok(())
        } else {
            Err("iOS device.ring could not start alarm playback.".to_owned())
        }
    }

    fn stop_ring(&self) {
        (self.stop_fn)();
    }
}

/// iOS C ABI: registers native `AVAudioSession.playback` ringer callbacks.
#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn ofo_register_device_ringer(
    start_fn: Option<extern "C" fn(u32) -> u8>,
    stop_fn: Option<extern "C" fn()>,
) -> u8 {
    let (Some(start_fn), Some(stop_fn)) = (start_fn, stop_fn) else {
        return 0;
    };
    u8::from(register_device_ring_hook(std::sync::Arc::new(
        CDeviceRinger { start_fn, stop_fn },
    )))
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_ofo_ofo_1ozi_OfoOziKeystoreEnvelope_nativeRegisterEnvelope<
    'local,
>(
    mut env: jni::EnvUnowned<'local>,
    thiz: jni::objects::JObject<'local>,
) -> jni::sys::jboolean {
    use jni::errors::ThrowRuntimeExAndDefault;

    env.with_env(|env| -> jni::errors::Result<jni::sys::jboolean> {
        if thiz.as_raw().is_null() {
            return Ok(false);
        }
        let vm = env.get_java_vm()?;
        let target = env.new_global_ref(thiz)?;
        let registered =
            ofo_keyring::register_process_envelope(std::sync::Arc::new(JniKeystoreEnvelope {
                vm,
                target,
            }));
        Ok(registered)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
