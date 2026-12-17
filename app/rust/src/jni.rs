//! JNI entry points for the Android lock-screen notification: `SyncMarkNative` in
//! `android/app/src/main/kotlin/dev/syncmark/syncmark_app/SyncMarkNative.kt` declares them as
//! `@JvmStatic external fun`. Each returns the JSON reply of [`crate::native::run`].
//!
//! Built on every platform (so it is compiled and linted on the host) but only called on Android.

use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong, jstring};
use jni::JNIEnv;

use crate::native::{run, Action};

fn reply(env: &mut JNIEnv, path: &JString, action: Action, now: jlong) -> jstring {
    let json = match env.get_string(path) {
        Ok(path) => run(&String::from(path), action, now),
        Err(e) => format!(r#"{{"live":null,"error":"bad path: {e}"}}"#),
    };
    // A failure here leaves a Java exception pending, which the caller sees.
    env.new_string(json).map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[no_mangle]
pub extern "system" fn Java_dev_syncmark_syncmark_1app_SyncMarkNative_view<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    path: JString<'l>,
    now: jlong,
) -> jstring {
    reply(&mut env, &path, Action::View, now)
}

#[no_mangle]
pub extern "system" fn Java_dev_syncmark_syncmark_1app_SyncMarkNative_turn<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    path: JString<'l>,
    delta: jint,
    now: jlong,
) -> jstring {
    reply(&mut env, &path, Action::Turn { forward: delta > 0 }, now)
}

#[no_mangle]
pub extern "system" fn Java_dev_syncmark_syncmark_1app_SyncMarkNative_setPage<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    path: JString<'l>,
    page: jint,
    now: jlong,
) -> jstring {
    reply(&mut env, &path, Action::SetPage(page.clamp(1, jint::from(u16::MAX)) as u16), now)
}

#[no_mangle]
pub extern "system" fn Java_dev_syncmark_syncmark_1app_SyncMarkNative_start<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    path: JString<'l>,
    now: jlong,
) -> jstring {
    reply(&mut env, &path, Action::Start, now)
}

#[no_mangle]
pub extern "system" fn Java_dev_syncmark_syncmark_1app_SyncMarkNative_end<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    path: JString<'l>,
    now: jlong,
) -> jstring {
    reply(&mut env, &path, Action::End, now)
}
