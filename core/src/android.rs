//! What Android's app hands the core at start: the Java VM and the app's context, through
//! which iroh's DNS reads the resolvers of the network the app is on (the VPN's when one is
//! up). Without them it logs "ndk_context not initialized" and asks public resolvers instead.

use jni::{
    EnvUnowned,
    errors::ThrowRuntimeExAndDefault,
    objects::{JClass, JObject},
};

/// `CoreContext.install(context)` in the app, once at start, before the first `Mau`. The
/// library is loaded by `System.loadLibrary` for this, then used through JNA as one copy.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_relsett_mau_CoreContext_install<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    context: JObject<'local>,
) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    env.with_env(|env| -> jni::errors::Result<()> {
        if ONCE.is_completed() {
            return Ok(());
        }
        let vm = env.get_java_vm()?;
        // Kept for the life of the process, as iroh asks.
        let context = env.new_global_ref(&context)?;
        ONCE.call_once(|| unsafe {
            iroh::dns::install_android_jni_context(vm.get_raw().cast(), context.into_raw().cast());
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
