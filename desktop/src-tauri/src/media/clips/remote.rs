//! O rascunho do clipe lido pela rede, aos pedaços (`Range`), para o [`super::trim`]: o corte
//! baixa só o trecho escolhido e o índice do MP4, não os 2 minutos.

use std::io::{self, Read, Seek, SeekFrom};

/// Cada pedido busca 1 MiB.
const BLOCK: u64 = 1024 * 1024;

/// Um arquivo HTTP com `Read + Seek`.
///
/// # Bloqueia
///
/// Cada leitura fora do bloco guardado é um pedido HTTP: só usar dentro de `spawn_blocking`.
pub struct RemoteFile {
    client: reqwest::Client,
    url: String,
    size: u64,
    pos: u64,
    block: Option<(u64, Vec<u8>)>,
    /// Quantos bytes vieram pela rede, para o log.
    pub fetched: u64,
}

fn http_error(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("o rascunho não veio: {error}"))
}

/// O total de `Content-Range: bytes 0-0/<total>`.
fn total_of(content_range: &str) -> Option<u64> {
    content_range.rsplit_once('/')?.1.trim().parse().ok()
}

impl RemoteFile {
    pub fn open(client: reqwest::Client, url: String) -> io::Result<Self> {
        let mut file = Self {
            client,
            url,
            size: 0,
            pos: 0,
            block: None,
            fetched: 0,
        };
        // O primeiro bloco já diz o tamanho.
        file.fetch(0)?;
        Ok(file)
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// Busca o bloco que começa em `at`.
    fn fetch(&mut self, at: u64) -> io::Result<()> {
        let client = self.client.clone();
        let url = self.url.clone();
        let last = at + BLOCK - 1;
        let (data, total) = tauri::async_runtime::block_on(async move {
            let response = client
                .get(&url)
                .header(reqwest::header::RANGE, format!("bytes={at}-{last}"))
                .send()
                .await
                .map_err(http_error)?;
            let status = response.status();
            let total = match status.as_u16() {
                206 => response
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(total_of),
                // Um servidor sem `Range` manda tudo: serve, se for do começo.
                200 if at == 0 => response.content_length(),
                _ => return Err(http_error(format!("HTTP {status}"))),
            }
            .ok_or_else(|| http_error("sem o tamanho"))?;
            let data = response.bytes().await.map_err(http_error)?.to_vec();
            Ok::<_, io::Error>((data, total))
        })?;
        self.size = total;
        self.fetched += data.len() as u64;
        self.block = Some((at, data));
        Ok(())
    }
}

impl Read for RemoteFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.size {
            return Ok(0);
        }
        let inside = |block: &Option<(u64, Vec<u8>)>, pos: u64| {
            block
                .as_ref()
                .is_some_and(|(start, data)| pos >= *start && pos < start + data.len() as u64)
        };
        if !inside(&self.block, self.pos) {
            self.fetch(self.pos)?;
            if !inside(&self.block, self.pos) {
                return Err(http_error("o servidor mandou menos do que o pedido"));
            }
        }
        let (start, data) = self.block.as_ref().expect("bloco buscado acima");
        let from = (self.pos - start) as usize;
        let count = buf.len().min(data.len() - from);
        buf[..count].copy_from_slice(&data[from..from + count]);
        self.pos += count as u64;
        Ok(count)
    }
}

impl Seek for RemoteFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.size.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "posição inválida"))?;
        self.pos = pos;
        Ok(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// Um servidor HTTP de uma conexão por pedido que entende `Range`.
    fn serve(data: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut range = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        let (a, b) = value.trim().split_once('-').unwrap();
                        range = Some((a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                    }
                }
                let (a, b) = range.unwrap();
                let b = b.min(data.len() - 1);
                let body = &data[a..=b];
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{b}/{}\r\nConnection: close\r\n\r\n",
                    body.len(),
                    data.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        format!("http://{address}/rascunho.mp4")
    }

    #[test]
    fn reads_and_seeks_across_blocks() {
        let data: Vec<u8> = (0..3 * BLOCK as usize + 10)
            .map(|n| (n % 251) as u8)
            .collect();
        let url = serve(data.clone());
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut file = RemoteFile::open(reqwest::Client::new(), url).unwrap();
        assert_eq!(file.size(), data.len() as u64);

        file.seek(SeekFrom::Start(BLOCK - 4)).unwrap();
        let mut buf = [0u8; 8];
        file.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, &data[BLOCK as usize - 4..BLOCK as usize + 4]);

        file.seek(SeekFrom::End(-3)).unwrap();
        let mut tail = Vec::new();
        file.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, &data[data.len() - 3..]);
        // Três blocos: o do começo, o segundo e o último.
        assert!(file.fetched < data.len() as u64);
    }

    #[test]
    fn reads_the_total_from_the_content_range() {
        assert_eq!(total_of("bytes 0-0/1234"), Some(1234));
        assert_eq!(total_of("bytes 0-0/*"), None);
    }
}
