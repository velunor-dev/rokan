//! One script call: the vendored runner starts `<engine> __js` (the agent itself), sends the request on stdin and
//! owns the child's environment, time limit and process-group kill. `ctx` describes this host as the agent sees it.
//! Callers check trust and plugin state first; the function and its arguments are checked here.

use std::path::Path;

use rokan_collect::sites::Installer;
use rokan_plugin_core::call::{self, Ctx, Function, Kind, Request};
use rokan_plugin_core::manifest::Manifest;
use serde_json::Value;

use crate::manage::{Manager, packages};

pub(crate) fn host_ctx(
    manager: &Manager,
    manifest: &Manifest,
    package_dir: &Path,
    data_dir: &Path,
    old_version: Option<&str>,
    source_version: Option<&str>,
) -> Ctx {
    let release = crate::source::text(&manager.etc, "os-release")
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    Ctx {
        arch: std::env::consts::ARCH.into(),
        data_dir: data_dir.into(),
        distro: call::os_release(&release, "ID"),
        distro_version: call::os_release(&release, "VERSION_ID"),
        id: manifest.id.clone(),
        old_version: old_version.map(Into::into),
        package_dir: package_dir.into(),
        package_manager: package_manager(manager).map(Into::into),
        source_version: source_version.map(Into::into),
        version: manifest.version.clone(),
    }
}

pub(crate) fn package_manager(manager: &Manager) -> Option<&'static str> {
    packages::installer(&manager.limits).map(|installer| match installer {
        Installer::Apt => "apt",
        Installer::Dnf => "dnf",
        Installer::Pacman => "pacman",
    })
}

pub(crate) fn call(
    engine: &Path,
    manifest: &Manifest,
    ctx: Ctx,
    function: &Function,
    args: Option<Value>,
    cancel: &dyn Fn() -> bool,
    log: &mut dyn FnMut(String),
) -> Result<Value, call::Error> {
    let (args, limit) = call::check_call(manifest, function, args.as_ref()).map_err(|message| call::Error { kind: Kind::Args, message })?;
    let request = Request {
        dir: ctx.package_dir.clone(),
        function: function.name(),
        ctx,
        args,
        seconds: limit.as_secs(),
    };
    call::call(engine, manifest, request, cancel, log)
}
