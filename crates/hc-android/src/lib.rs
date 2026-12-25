//! Hypercube on Android: the library the app's Java activity loads
//! (`libhypercube.so`). It starts the app (`android_main`, called by the
//! `android-activity` glue on its own thread) and receives the Java side's
//! answers: files chosen in the picker or sent to the app, camera frames,
//! photos, and updates that were not installed. Everything else is in `hc-app`.
//!
//! `unsafe` is allowed here because Android finds these functions by their
//! exact, unmangled names, and `#[unsafe(no_mangle)]` is how Rust gives a
//! function such a name. The functions themselves do nothing unsafe.
//!
//! On other systems this library is empty.

#![cfg_attr(target_os = "android", allow(unsafe_code))]

#[cfg(target_os = "android")]
mod android {
    use jni::EnvUnowned;
    use jni::errors::ThrowRuntimeExAndDefault;
    use jni::objects::{JByteArray, JObject, JString};
    use jni::sys::{jboolean, jint};

    /// Started by the `android-activity` glue once the activity exists.
    #[unsafe(no_mangle)]
    fn android_main(app: slint::android::AndroidApp) {
        hc_app::android::main(app);
    }

    /// `HypercubeActivity.onPicked(int id, String paths)`: files chosen in
    /// the picker (request `id`), or sent to the app (`id` 0); one path a
    /// line, already copied into the app's folder.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onPicked<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        id: jint,
        paths: JString<'caller>,
    ) {
        env.with_env(|env| -> jni::errors::Result<()> {
            let paths = if paths.is_null() {
                String::new()
            } else {
                paths.try_to_string(env)?
            };
            hc_app::android::picked(id, paths);
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    /// `HypercubeActivity.onFrame(byte[] rgba, int width, int height)`: a
    /// camera preview frame, upright.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onFrame<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        rgba: JByteArray<'caller>,
        width: jint,
        height: jint,
    ) {
        env.with_env(|env| -> jni::errors::Result<()> {
            let data = env.convert_byte_array(&rgba)?;
            if let (Ok(w), Ok(h)) = (u32::try_from(width), u32::try_from(height)) {
                hc_app::android::frame(data, w, h);
            }
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    /// `HypercubeActivity.onTest(String action)`: the emulator check
    /// pressing a button (`open`, `save`, `scan`, `camera`, `sheet`,
    /// `leftovers` or `update`).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onTest<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        action: JString<'caller>,
    ) {
        env.with_env(|env| -> jni::errors::Result<()> {
            hc_app::android::test_action(action.try_to_string(env)?);
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    /// `HypercubeActivity.onInstall(String answer)`: an update was not
    /// installed (`cancelled` or `failed`).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onInstall<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        answer: JString<'caller>,
    ) {
        env.with_env(|env| -> jni::errors::Result<()> {
            hc_app::android::install_answer(answer.try_to_string(env)?);
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    /// `HypercubeActivity.onAside()`: the app is put aside, and Android may
    /// end it at any moment.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onAside<'caller>(
        _env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
    ) {
        hc_app::android::aside();
    }

    /// `HypercubeActivity.onCopying(String name, boolean failed)`: a file
    /// is being copied into the app, or could not be.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onCopying<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        name: JString<'caller>,
        failed: jboolean,
    ) {
        env.with_env(|env| -> jni::errors::Result<()> {
            hc_app::android::copying(name.try_to_string(env)?, failed);
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    /// `HypercubeActivity.onSavedBack(String path, String answer)`: whether
    /// a saved file also reached the document it came from.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onSavedBack<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        path: JString<'caller>,
        answer: JString<'caller>,
    ) {
        env.with_env(|env| -> jni::errors::Result<()> {
            let path = path.try_to_string(env)?;
            hc_app::android::saved_back(path.into(), answer.try_to_string(env)?);
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    /// `HypercubeActivity.onPhoto(String path)`: a photo taken (or `!` and
    /// why it failed).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_app_hypercube_HypercubeActivity_onPhoto<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        path: JString<'caller>,
    ) {
        env.with_env(|env| -> jni::errors::Result<()> {
            hc_app::android::photo(path.try_to_string(env)?);
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }
}
