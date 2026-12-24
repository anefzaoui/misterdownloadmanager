//! The native calls of the browser's look for a page's videos (`PageVideoNative`, in
//! `PageVideos.kt`): the full edition's only ([`mdm_app::android::pagevideo`]).

use jni::objects::{JObject, JString};

use crate::browser::{java, text};

/// `work`, or None when it panicked: a page's notes and its servers' answers are any site's, and
/// a panic that reached Java would end the app. The log says where, not what (no address).
fn caught<T>(name: &str, work: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .inspect_err(|_| log::error!("page videos: {name} panicked"))
        .ok()
}

/// `PageVideoNative.texts()`: the sheet's own words, in the interface's language (JSON).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_misterdownloadmanager_android_PageVideoNative_texts<'local>(
    mut env: jni::EnvUnowned<'local>,
    _this: JObject<'local>,
) -> JString<'local> {
    env.with_env(|env| java(env, Some(mdm_app::android::pagevideo::texts_json())))
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// `PageVideoNative.known(url)`: 1 when yt-dlp has a reader for this page, which then finds its
/// video better than the page's requests do.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_misterdownloadmanager_android_PageVideoNative_known<'local>(
    mut env: jni::EnvUnowned<'local>,
    _this: JObject<'local>,
    url: JString<'local>,
) -> jni::sys::jint {
    env.with_env(|env| {
        let url = text(env, &url)?;
        let known = caught("known", || mdm_app::android::pagevideo::known(&url));
        Ok::<_, jni::errors::Error>(i32::from(known.unwrap_or(false)))
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// `PageVideoNative.find(json)`: the page's videos (JSON), null when its notes can't be read (or
/// the look failed: the page is then looked up as before). It asks the page's servers: never on
/// the main thread.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_misterdownloadmanager_android_PageVideoNative_find<'local>(
    mut env: jni::EnvUnowned<'local>,
    _this: JObject<'local>,
    json: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| {
        let json = text(env, &json)?;
        let found = caught("find", || mdm_app::android::pagevideo::find(&json));
        java(env, found.and_then(Result::ok))
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// `PageVideoNative.take(json)`: the quality tapped, to MDM; null when it went, else why not.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_misterdownloadmanager_android_PageVideoNative_take<'local>(
    mut env: jni::EnvUnowned<'local>,
    _this: JObject<'local>,
    json: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| {
        let json = text(env, &json)?;
        let taken = caught("take", || mdm_app::android::pagevideo::take(&json));
        java(
            env,
            taken
                .unwrap_or_else(|| Err("MDM couldn't take it".into()))
                .err(),
        )
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}
