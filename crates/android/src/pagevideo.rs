//! The native calls of the browser's look for a page's videos (`PageVideoNative`, in
//! `PageVideos.kt`): the full edition's only ([`mdm_app::android::pagevideo`]).

use jni::objects::{JObject, JString};

use crate::browser::{java, text};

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
        Ok::<_, jni::errors::Error>(i32::from(mdm_app::android::pagevideo::known(&url)))
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// `PageVideoNative.find(json)`: the page's videos (JSON), null when its notes can't be read. It
/// asks the page's servers: never on the main thread.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_misterdownloadmanager_android_PageVideoNative_find<'local>(
    mut env: jni::EnvUnowned<'local>,
    _this: JObject<'local>,
    json: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| {
        let json = text(env, &json)?;
        java(env, mdm_app::android::pagevideo::find(&json).ok())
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
        java(env, mdm_app::android::pagevideo::take(&json).err())
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}
