//! Mirrors RokanViews/Forwards/ForwardSheet.swift inUse. Windows can deny reserved ports.
use std::io::ErrorKind;
use std::net::TcpListener;

pub(crate) fn in_use(host: &str, port: u16) -> bool {
    TcpListener::bind((host, port)).is_err_and(|e| matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied))
}
