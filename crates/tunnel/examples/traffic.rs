//! What scripts/tunnel-linux-tests.sh sends through a tunnel; its images have no language or socat to do it with.
//!
//!   key <directory>                      make a private key there, print the public one
//!   serve <address>                      answer the commands below over TCP, and echo UDP packets
//!   pull <address> <bytes> [<MB/s>]      receive and compare checksums
//!   push <address> <bytes>               send and compare checksums
//!   measure <address> <seconds>          receive for that long, print bytes and seconds
//!   echo <address> <packets> <size>      print how many packets came back unchanged
//!
//! A TCP client sends the first letter of its command and the number of bytes. Each block of data begins with its
//! number, so that a lost, repeated or moved block changes the checksum. UDP packets leave at 500 KB/s, which QUIC's
//! congestion control still lets through at the loss of the test; above that rate the tunnel drops packets.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use ring::digest::{Context, Digest, SHA256};

const BLOCK: usize = 64 << 10;

fn blocks(total: u64, mut each: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    let mut block: Vec<u8> = (0..BLOCK as u32).map(|n| (n.wrapping_mul(2654435761) >> 24) as u8).collect();
    let mut left = total;
    for number in 0u64.. {
        if left == 0 {
            break;
        }
        block[..8].copy_from_slice(&number.to_le_bytes());
        let length = left.min(BLOCK as u64);
        each(&block[..length as usize])?;
        left -= length;
    }
    Ok(())
}

fn send(stream: &mut TcpStream, total: u64) -> io::Result<Digest> {
    let mut hash = Context::new(&SHA256);
    blocks(total, |block| {
        hash.update(block);
        stream.write_all(block)
    })?;
    Ok(hash.finish())
}

fn receive(stream: &mut TcpStream, total: u64, rate: Option<u64>) -> io::Result<Digest> {
    let mut hash = Context::new(&SHA256);
    let mut buffer = vec![0; BLOCK];
    let mut left = total;
    let begun = Instant::now();
    while left > 0 {
        let most = left.min(BLOCK as u64) as usize;
        let read = stream.read(&mut buffer[..most])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        hash.update(&buffer[..read]);
        left -= read as u64;
        if let Some(rate) = rate {
            let due = Duration::from_micros((total - left) / rate);
            thread::sleep(due.saturating_sub(begun.elapsed()));
        }
    }
    Ok(hash.finish())
}

fn answer(mut stream: TcpStream) -> io::Result<()> {
    let mut request = [0; 9];
    stream.read_exact(&mut request)?;
    let [command, total @ ..] = request;
    let total = u64::from_be_bytes(total);
    match command {
        b'm' => blocks(u64::MAX, |block| stream.write_all(block)),
        b'p' => {
            let hash = send(&mut stream, total)?;
            stream.write_all(hash.as_ref())
        }
        _ => {
            let hash = receive(&mut stream, total, None)?;
            stream.write_all(hash.as_ref())
        }
    }
}

fn serve(address: &str) -> io::Result<()> {
    let udp = UdpSocket::bind(address)?;
    thread::spawn(move || {
        let mut packet = vec![0; 65535];
        loop {
            if let Ok((length, from)) = udp.recv_from(&mut packet) {
                let _ = udp.send_to(&packet[..length], from);
            }
        }
    });
    for stream in TcpListener::bind(address)?.incoming() {
        let stream = stream?;
        thread::spawn(move || answer(stream));
    }
    Ok(())
}

fn request(address: &str, command: u8, total: u64) -> io::Result<TcpStream> {
    let mut stream = TcpStream::connect(address)?;
    stream.write_all(&[&[command][..], &total.to_be_bytes()].concat())?;
    Ok(stream)
}

fn compare(stream: &mut TcpStream, ours: &Digest) -> io::Result<()> {
    let mut theirs = [0; 32];
    stream.read_exact(&mut theirs)?;
    if stream.read(&mut [0])? != 0 || theirs != ours.as_ref() {
        return Err(io::Error::other("the checksums differ"));
    }
    Ok(())
}

fn measure(address: &str, seconds: u64) -> io::Result<()> {
    let mut stream = request(address, b'm', 0)?;
    let mut buffer = vec![0; BLOCK];
    let (begun, mut bytes) = (Instant::now(), 0);
    while begun.elapsed() < Duration::from_secs(seconds) {
        bytes += stream.read(&mut buffer)?;
    }
    println!("{bytes} {:.3}", begun.elapsed().as_secs_f64());
    Ok(())
}

fn echo(address: &str, packets: u32, size: usize) -> io::Result<()> {
    let any = if address.starts_with('[') { "[::]:0" } else { "0.0.0.0:0" };
    let socket = UdpSocket::bind(any)?;
    socket.connect(address)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let content = move |number: u32| -> Vec<u8> { number.to_be_bytes().into_iter().cycle().take(size).collect() };
    let sender = socket.try_clone()?;
    let sending = thread::spawn(move || {
        for number in 0..packets {
            let _ = sender.send(&content(number));
            thread::sleep(Duration::from_micros(2 * size as u64));
        }
    });
    let mut seen = HashSet::new();
    let mut packet = vec![0; 65535];
    while seen.len() < packets as usize
        && let Ok(length) = socket.recv(&mut packet)
    {
        let number = packet.first_chunk().map(|bytes| u32::from_be_bytes(*bytes)).ok_or(io::ErrorKind::InvalidData)?;
        if packet[..length] != content(number) || !seen.insert(number) {
            return Err(io::Error::other("a packet came back changed or twice"));
        }
    }
    sending.join().map_err(|_| io::ErrorKind::Other)?;
    println!("{}", seen.len());
    Ok(())
}

fn main() -> io::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let number = |text: &str| text.parse::<u64>().map_err(io::Error::other);
    match words[..] {
        ["key", directory] => {
            let (document, key) = rokan_tunnel::generate();
            std::fs::write(Path::new(directory).join("key"), document)?;
            println!("{}", String::from(key));
            Ok(())
        }
        ["serve", address] => serve(address),
        ["pull", address, bytes] | ["pull", address, bytes, _] => {
            let bytes = number(bytes)?;
            let rate = words.get(3).map(|rate| number(rate)).transpose()?;
            let mut stream = request(address, b'p', bytes)?;
            let hash = receive(&mut stream, bytes, rate)?;
            compare(&mut stream, &hash)
        }
        ["push", address, bytes] => {
            let bytes = number(bytes)?;
            let mut stream = request(address, b'u', bytes)?;
            let hash = send(&mut stream, bytes)?;
            compare(&mut stream, &hash)
        }
        ["measure", address, seconds] => measure(address, number(seconds)?),
        ["echo", address, packets, size] => echo(address, number(packets)? as u32, number(size)? as usize),
        _ => Err(io::Error::other("see the top of traffic.rs")),
    }
}
