//! O AAC do áudio dos clipes, pelo encoder AAC do próprio Windows (Media Foundation), decisão 7
//! do plano da v1.1.
//!
//! O encoder é um MFT síncrono: recebe PCM de 16 bits e devolve um frame AAC cru (sem ADTS) por
//! amostra de saída, que é como o MP4 guarda. Sem o encoder (Windows N sem o Media Feature Pack),
//! a chamada falha e o clipe sai sem som.

use std::mem::ManuallyDrop;

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

use super::hr::hr;
use super::pipeline::start_media_foundation;
use crate::error::AppError;
use crate::media::clips::mux::{AAC_BITRATE, AAC_FRAME};
use crate::media::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};

/// AAC-LC, nível 2 (o `MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION` do estéreo a 48 kHz).
const AAC_LC_LEVEL_2: u32 = 0x29;

/// Bytes por amostra de PCM, somando os canais.
const BLOCK: u32 = 2 * AUDIO_CHANNELS as u32;

fn media_type(subtype: &windows::core::GUID) -> Result<IMFMediaType, AppError> {
    // SAFETY: chamadas COM num tipo de mídia criado aqui.
    unsafe {
        let media = MFCreateMediaType().map_err(hr("MFCreateMediaType"))?;
        media
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(hr("MF_MT_MAJOR_TYPE"))?;
        media
            .SetGUID(&MF_MT_SUBTYPE, subtype)
            .map_err(hr("MF_MT_SUBTYPE"))?;
        media
            .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
            .map_err(hr("MF_MT_AUDIO_BITS_PER_SAMPLE"))?;
        media
            .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)
            .map_err(hr("MF_MT_AUDIO_SAMPLES_PER_SECOND"))?;
        media
            .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS as u32)
            .map_err(hr("MF_MT_AUDIO_NUM_CHANNELS"))?;
        Ok(media)
    }
}

fn encoder() -> Result<IMFTransform, AppError> {
    start_media_foundation()?;
    // SAFETY: o `CoInitializeEx` só garante o COM na thread (se já estiver pronto em outro modo,
    // devolve um erro que não importa); o resto são chamadas COM em objetos criados aqui.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let transform: IMFTransform = CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER)
            .map_err(hr("AACMFTEncoder"))?;

        let input = media_type(&MFAudioFormat_PCM)?;
        input
            .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, BLOCK)
            .map_err(hr("MF_MT_AUDIO_BLOCK_ALIGNMENT"))?;
        input
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AUDIO_SAMPLE_RATE * BLOCK)
            .map_err(hr("MF_MT_AUDIO_AVG_BYTES_PER_SECOND"))?;

        let output = media_type(&MFAudioFormat_AAC)?;
        output
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AAC_BITRATE / 8)
            .map_err(hr("MF_MT_AUDIO_AVG_BYTES_PER_SECOND"))?;
        // 0: frames crus, sem ADTS (o MP4 leva a configuração no cabeçalho da trilha).
        output
            .SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)
            .map_err(hr("MF_MT_AAC_PAYLOAD_TYPE"))?;
        output
            .SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, AAC_LC_LEVEL_2)
            .map_err(hr("MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION"))?;

        // A documentação pede a entrada antes da saída; se este Windows recusar, tenta ao contrário.
        let in_first = transform
            .SetInputType(0, &input, 0)
            .and_then(|()| transform.SetOutputType(0, &output, 0));
        if in_first.is_err() {
            transform
                .SetOutputType(0, &output, 0)
                .map_err(hr("SetOutputType (AAC)"))?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(hr("SetInputType (AAC)"))?;
        }
        transform
            .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
            .map_err(hr("MFT_MESSAGE_NOTIFY_BEGIN_STREAMING"))?;
        transform
            .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
            .map_err(hr("MFT_MESSAGE_NOTIFY_START_OF_STREAM"))?;
        Ok(transform)
    }
}

/// Uma amostra de entrada com `bytes` de PCM, começando em `time` (100 ns).
fn input_sample(bytes: &[u8], time: i64) -> Result<IMFSample, AppError> {
    let len = bytes.len() as u32;
    // SAFETY: o buffer tem `len` bytes; a cópia acontece entre o `Lock` e o `Unlock`.
    unsafe {
        let buffer = MFCreateMemoryBuffer(len).map_err(hr("MFCreateMemoryBuffer"))?;
        let mut ptr = std::ptr::null_mut();
        buffer
            .Lock(&mut ptr, None, None)
            .map_err(hr("IMFMediaBuffer::Lock"))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = buffer.Unlock();
        buffer
            .SetCurrentLength(len)
            .map_err(hr("SetCurrentLength"))?;
        let sample = MFCreateSample().map_err(hr("MFCreateSample"))?;
        sample.AddBuffer(&buffer).map_err(hr("AddBuffer"))?;
        sample.SetSampleTime(time).map_err(hr("SetSampleTime"))?;
        let duration = i64::from(len / BLOCK) * 10_000_000 / i64::from(AUDIO_SAMPLE_RATE);
        sample
            .SetSampleDuration(duration)
            .map_err(hr("SetSampleDuration"))?;
        Ok(sample)
    }
}

/// Tira todas as saídas prontas do encoder.
fn drain(transform: &IMFTransform, out: &mut Vec<Vec<u8>>) -> Result<(), AppError> {
    // SAFETY: chamada COM em interface válida.
    let info = unsafe { transform.GetOutputStreamInfo(0) }.map_err(hr("GetOutputStreamInfo"))?;
    let provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
    loop {
        let sample = if provides {
            None
        } else {
            // SAFETY: a amostra e o buffer são criados aqui e entregues ao encoder abaixo.
            unsafe {
                let sample = MFCreateSample().map_err(hr("MFCreateSample"))?;
                let buffer = MFCreateMemoryBuffer(info.cbSize.max(8192))
                    .map_err(hr("MFCreateMemoryBuffer"))?;
                sample.AddBuffer(&buffer).map_err(hr("AddBuffer"))?;
                Some(sample)
            }
        };
        let mut buffer = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0u32;
        // SAFETY: `buffer` vive durante a chamada; o que vier em `pSample` e `pEvents` é tomado ou
        // solto logo abaixo, uma vez só.
        let result =
            unsafe { transform.ProcessOutput(0, std::slice::from_mut(&mut buffer), &mut status) };
        // SAFETY: idem.
        let sample = unsafe { ManuallyDrop::take(&mut buffer.pSample) };
        // SAFETY: idem.
        unsafe { ManuallyDrop::drop(&mut buffer.pEvents) };
        match result {
            Ok(()) => {}
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
            Err(error) => return Err(hr("ProcessOutput (AAC)")(error)),
        }
        let Some(sample) = sample else {
            continue;
        };
        // SAFETY: `sample` é uma IMFSample válida; os bytes são copiados antes do `Unlock`.
        unsafe {
            let media = sample
                .ConvertToContiguousBuffer()
                .map_err(hr("ConvertToContiguousBuffer"))?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            media
                .Lock(&mut ptr, None, Some(&mut len))
                .map_err(hr("IMFMediaBuffer::Lock"))?;
            let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
            let _ = media.Unlock();
            if !data.is_empty() {
                out.push(data);
            }
        }
    }
}

/// Codifica `pcm` (estéreo intercalado a 48 kHz) em frames AAC crus, de 1024 amostras cada.
///
/// # Bloqueia
///
/// Uns 100 ms para 2 min de áudio. Só chamar fora da thread da interface.
pub fn encode_aac(pcm: &[i16]) -> Result<Vec<Vec<u8>>, AppError> {
    let transform = encoder()?;
    let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let chunk = AAC_FRAME * BLOCK as usize;
    let mut out = Vec::with_capacity(pcm.len() / (AAC_FRAME * AUDIO_CHANNELS) + 2);
    for (n, piece) in bytes.chunks(chunk).enumerate() {
        let time = (n * AAC_FRAME) as i64 * 10_000_000 / i64::from(AUDIO_SAMPLE_RATE);
        let sample = input_sample(piece, time)?;
        loop {
            // SAFETY: chamada COM em interface válida, com uma amostra criada aqui.
            match unsafe { transform.ProcessInput(0, &sample, 0) } {
                Ok(()) => break,
                Err(error) if error.code() == MF_E_NOTACCEPTING => drain(&transform, &mut out)?,
                Err(error) => return Err(hr("ProcessInput (AAC)")(error)),
            }
        }
        drain(&transform, &mut out)?;
    }
    // SAFETY: chamadas COM em interface válida.
    unsafe {
        transform
            .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)
            .map_err(hr("MFT_MESSAGE_NOTIFY_END_OF_STREAM"))?;
        transform
            .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
            .map_err(hr("MFT_MESSAGE_COMMAND_DRAIN"))?;
    }
    drain(&transform, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_second_of_tone_becomes_about_47_frames() {
        let pcm: Vec<i16> = (0..AUDIO_SAMPLE_RATE as usize)
            .flat_map(|n| {
                let value =
                    ((n as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 8_000.0) as i16;
                [value, value]
            })
            .collect();
        let frames = encode_aac(&pcm).expect("o Windows do CI tem o encoder AAC");
        // 48000 / 1024 = 46,9, mais o atraso do encoder.
        assert!((46..=50).contains(&frames.len()), "{} frames", frames.len());
        assert!(frames
            .iter()
            .all(|frame| !frame.is_empty() && frame.len() < 2_000));
    }
}
