/// Короткая мелодия из синусов в WAV (моно, 16 бит).
pub fn wav(notes: &[f32], note_seconds: f32, volume: f32) -> Vec<u8> {
    const RATE: u32 = 11_025;
    let per = (RATE as f32 * note_seconds) as usize;
    let mut samples = Vec::with_capacity(per * notes.len());
    for &freq in notes {
        for i in 0..per {
            let t = i as f32 / RATE as f32;
            let envelope = (i as f32 / per as f32 * std::f32::consts::PI).sin();
            let s = (t * freq * std::f32::consts::TAU).sin() * 0.7 + (t * freq * 2.0 * std::f32::consts::TAU).sin() * 0.3;
            samples.push((s * envelope * volume * i16::MAX as f32) as i16);
        }
    }
    let data = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}
