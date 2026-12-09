//! Loopback relay per provider host.

use std::collections::HashMap;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};

pub struct Relay {
    pub map: HashMap<&'static str, u16>,
    pub handles: Vec<tokio::task::JoinHandle<()>>,
}

impl Relay {
    pub fn shutdown(&self) {
        for h in &self.handles {
            h.abort();
        }
    }
}

pub async fn start(hosts: &[&'static str]) -> anyhow::Result<Arc<Relay>> {
    let mut map = HashMap::new();
    let mut handles = Vec::new();
    for host in hosts {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        map.insert(*host, port);
        let h = *host;
        handles.push(tokio::spawn(async move {
            loop {
                let Ok((client, _)) = listener.accept().await else { return };
                let Ok(upstream) = TcpStream::connect((h, 443)).await else { continue };
                tokio::spawn(pipe(client, upstream));
            }
        }));
    }
    Ok(Arc::new(Relay { map, handles }))
}

async fn pipe(mut a: TcpStream, mut b: TcpStream) {
    let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
}

pub const HOSTS: &[&str] = &[
    "api.deepgram.com",
    "api.groq.com",
    "generativelanguage.googleapis.com",
    "api.openai.com",
    "openrouter.ai",
    "api.anthropic.com",
];
