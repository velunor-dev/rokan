use rustls::{
    RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::Command,
    sync::Arc,
};

pub fn serve(count: usize, mut reply: impl FnMut(&str, &str, &[u8]) -> String + Send + 'static) -> (String, RootCertStore) {
    let tmp = tempfile::tempdir().unwrap();
    assert!(
        Command::new("openssl")
            .current_dir(tmp.path())
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-nodes",
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
                "-addext",
                "basicConstraints=CA:FALSE",
                "-keyout",
                "key",
                "-out",
                "cert"
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    let cert = CertificateDer::from_pem_file(tmp.path().join("cert")).unwrap();
    let key = PrivateKeyDer::from_pem_file(tmp.path().join("key")).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert.clone()).unwrap();
    #[expect(deprecated)]
    let config = Arc::new(ServerConfig::builder().with_no_client_auth().with_single_cert(vec![cert], key).unwrap());
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("https://{}", socket.local_addr().unwrap());
    let url = base.clone();
    std::thread::spawn(move || {
        for _ in 0..count {
            let mut stream = BufReader::new(StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), socket.accept().unwrap().0));
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap();
            let mut size = 0;
            for header in stream.by_ref().lines() {
                let header = header.unwrap();
                if header.is_empty() {
                    break;
                }
                if let Some(len) = header.strip_prefix("Content-Length: ") {
                    size = len.parse().unwrap();
                }
            }
            let mut body = vec![0; size];
            stream.read_exact(&mut body).unwrap();
            let _ = stream.get_mut().write_all(reply(&url, path, &body).as_bytes());
        }
    });
    (base, roots)
}
