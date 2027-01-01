//! O formato das mensagens entre o Rust e o Electron, no socket do [`super`].
//!
//! Cada quadro é `[u32 tamanho do cabeçalho][u32 tamanho do corpo][cabeçalho JSON][corpo]`, com os
//! números em little-endian. O corpo leva os bytes crus (miniaturas, prints), que em JSON virariam
//! uma lista de números. O outro lado é o `desktop/shell/frame.cjs`.

use std::io::{self, Read, Write};

use serde::{de::DeserializeOwned, Serialize};

/// O teto de cada parte de um quadro. Nada legítimo chega perto; passou, o fluxo está corrompido.
const MAX_PART: usize = 256 * 1024 * 1024;

/// Escreve um quadro inteiro.
pub fn write(out: &mut impl Write, header: &impl Serialize, body: &[u8]) -> io::Result<()> {
    let header = serde_json::to_vec(header)?;
    let mut frame = Vec::with_capacity(8 + header.len() + body.len());
    frame.extend_from_slice(&part_len(header.len())?);
    frame.extend_from_slice(&part_len(body.len())?);
    frame.extend_from_slice(&header);
    frame.extend_from_slice(body);
    out.write_all(&frame)
}

/// Lê o próximo quadro, ou `None` se o outro lado fechou entre um quadro e outro.
pub fn read<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<Option<(T, Vec<u8>)>> {
    let mut sizes = [0_u8; 8];
    match input.read_exact(&mut sizes) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let [a, b, c, d, e, f, g, h] = sizes;
    let header = read_part(input, u32::from_le_bytes([a, b, c, d]))?;
    let body = read_part(input, u32::from_le_bytes([e, f, g, h]))?;
    Ok(Some((serde_json::from_slice(&header)?, body)))
}

fn part_len(len: usize) -> io::Result<[u8; 4]> {
    match u32::try_from(len) {
        Ok(size) if len <= MAX_PART => Ok(size.to_le_bytes()),
        _ => Err(too_big()),
    }
}

fn read_part(input: &mut impl Read, len: u32) -> io::Result<Vec<u8>> {
    let len = len as usize;
    if len > MAX_PART {
        return Err(too_big());
    }
    let mut part = vec![0; len];
    input.read_exact(&mut part)?;
    Ok(part)
}

fn too_big() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "quadro grande demais")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn le_os_quadros_na_ordem_com_o_corpo() {
        let mut wire = Vec::new();
        write(&mut wire, &json!({ "t": "é" }), &[0, 255, 7]).unwrap();
        write(&mut wire, &json!(2), &[]).unwrap();

        let mut input = wire.as_slice();
        let (first, body): (Value, _) = read(&mut input).unwrap().unwrap();
        assert_eq!((first, body), (json!({ "t": "é" }), vec![0, 255, 7]));
        let (second, body): (Value, _) = read(&mut input).unwrap().unwrap();
        assert_eq!((second, body), (json!(2), vec![]));
        assert!(read::<Value>(&mut input).unwrap().is_none());
    }

    #[test]
    fn recusa_um_tamanho_absurdo() {
        let wire = [0xff_u8; 16];
        let error = read::<Value>(&mut wire.as_slice()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
