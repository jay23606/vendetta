//! A VM's network: passt in vhost-user mode, the guest's connections leaving
//! from this host's sockets. passt takes connections to the guest's gateway
//! to this host's loopback unless told not to; a VM gets that only when it is
//! a host whose coordinator listens there.

use std::{ffi::OsString, path::Path};

/// passt's arguments, serving `socket`. `host_loopback`: the gateway reaches
/// this host's loopback (a host joining a coordinator listening there).
pub fn passt_args(socket: &Path, host_loopback: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["--vhost-user", "--foreground", "--quiet"]
        .into_iter()
        .map(OsString::from)
        .collect();
    if !host_loopback {
        args.push("--no-map-gw".into());
    }
    args.push("--socket".into());
    args.push(socket.into());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_host_reaching_its_coordinator_maps_the_gateway_to_this_hosts_loopback() {
        let socket = Path::new("/run/user/1000/vm/passt.sock");
        let sandbox = passt_args(socket, false);
        assert!(
            sandbox.iter().any(|arg| arg == "--no-map-gw"),
            "{sandbox:?}"
        );
        assert_eq!(sandbox.last().unwrap(), socket.as_os_str());
        let host = passt_args(socket, true);
        assert!(!host.iter().any(|arg| arg == "--no-map-gw"), "{host:?}");
        assert!(
            !host
                .iter()
                .chain(&sandbox)
                .any(|arg| arg == "--map-host-loopback")
        );
    }
}
