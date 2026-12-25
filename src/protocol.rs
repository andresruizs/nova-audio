//! Protocolo USB del Arctis Nova 5/5X. Solo codifica y descodifica: no toca el hardware.
//!
//! Fuentes: documentación pública de HeadsetControl y Arctis Sound Manager.

use nova_proto::{Curve, Kind};

pub const VENDOR: u16 = 0x1038;
/// El único modelo sin rueda ChatMix.
pub const NOVA_5: u16 = 0x2232;
pub const PRODUCTS: [u16; 4] = [NOVA_5, 0x2253, 0x2255, 0x2264];
pub const MSG_SIZE: usize = 64;
pub const BANDS: usize = 10;

pub const CMD_STATUS: u8 = 0xb0;
pub const CMD_READ_AUDIO: u8 = 0x20;
const CMD_EQ: u8 = 0x33;
/// Graba lo anterior en la memoria de los auriculares.
pub const CMD_SAVE: u8 = 0x09;
pub const CMD_LIMITER: u8 = 0x27;
pub const CMD_MIC_VOLUME: u8 = 0x37;
pub const CMD_SIDETONE: u8 = 0x39;
pub const CMD_AUTO_OFF: u8 = 0xa3;
pub const CMD_LED: u8 = 0xae;

const FREQ_DISABLED: u16 = 20001;

/// Mensaje listo para escribir: el primer byte es el identificador de informe (0, no numerado).
pub fn packet(command: &[u8]) -> [u8; MSG_SIZE + 1] {
    let mut packet = [0; MSG_SIZE + 1];
    packet[1..=command.len()].copy_from_slice(command);
    packet
}

/// Código del brillo de la luz, de 0 (apagada) a 3.
pub fn led(level: u8) -> u8 {
    [0, 1, 4, 10][usize::from(level.min(3))]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Respuesta completa a `CMD_STATUS`.
    Status { online: bool, battery: u8, charging: bool, game: u8, chat: u8 },
    Battery(u8),
    Online(bool),
    Charging(bool),
    /// Rueda ChatMix (solo 5X), de 0 a 100.
    ChatMix { game: u8, chat: u8 },
}

/// `frame` empieza en el código de comando. Los mensajes desconocidos dan `None`.
pub fn parse_event(frame: &[u8]) -> Option<Event> {
    match *frame {
        [0xb0, conn, _, battery, charge, game, chat, ..] => Some(Event::Status {
            online: conn != 0x02,
            battery,
            charging: charge == 0x01,
            game,
            chat,
        }),
        [0xb7, level, ..] => Some(Event::Battery(level)),
        [0xb9, conn, ..] => Some(Event::Online(conn == 0x03)),
        [0xbb, charge, ..] => Some(Event::Charging(charge == 0x01)),
        [0x45, game, chat, ..] => Some(Event::ChatMix { game, chat }),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HwBand {
    pub freq: u16,
    /// 1 pico, 2 paso bajo, 3 paso alto, 4 estante grave, 5 estante agudo.
    pub kind: u8,
    pub gain_db: f32,
    pub q: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioSettings {
    /// Las 10 bandas tal y como llegan, para poder restaurarlas byte a byte.
    pub raw_bands: [u8; BANDS * 6],
    pub mic_volume: u8,
    pub sidetone: u8,
    pub limiter: bool,
}

impl AudioSettings {
    pub fn parse(frame: &[u8]) -> Option<Self> {
        if frame.len() < MSG_SIZE || frame[0] != CMD_READ_AUDIO {
            return None;
        }
        Some(Self {
            raw_bands: frame[1..61].try_into().ok()?,
            mic_volume: frame[61],
            sidetone: frame[62],
            limiter: frame[63] == 1,
        })
    }

    pub fn bands(&self) -> Vec<HwBand> {
        self.raw_bands
            .chunks_exact(6)
            .map(|b| HwBand {
                freq: u16::from_le_bytes([b[0], b[1]]),
                kind: b[2],
                gain_db: f32::from(b[3]) / 2.0 - 10.0,
                q: f32::from(u16::from_le_bytes([b[4], b[5]])) / 1000.0,
            })
            .filter(|b| b.freq != FREQ_DISABLED)
            .collect()
    }
}

/// Las bandas de una curva que hacen algo.
pub fn from_curve(curve: &Curve) -> Vec<HwBand> {
    (0..BANDS)
        .filter(|i| curve.gains[*i] != 0.0 || !curve.types[*i].uses_gain())
        .map(|i| HwBand {
            freq: curve.freqs[i].round() as u16,
            kind: match curve.types[i] {
                Kind::Peak => 1,
                Kind::LowPass => 2,
                Kind::HighPass => 3,
                Kind::LowShelf => 4,
                Kind::HighShelf => 5,
            },
            gain_db: curve.gains[i],
            q: curve.q[i],
        })
        .collect()
}

/// Comando de EQ con bandas ya codificadas. No lo guarda en la memoria de los auriculares.
pub fn eq_command_raw(raw: &[u8; BANDS * 6]) -> Vec<u8> {
    let mut cmd = vec![CMD_EQ];
    cmd.extend_from_slice(raw);
    cmd
}

pub fn encode_bands(bands: &[HwBand]) -> Result<[u8; BANDS * 6], String> {
    if bands.len() > BANDS {
        return Err(format!("máximo {BANDS} bandas"));
    }
    let mut raw = [0u8; BANDS * 6];
    for (i, out) in raw.chunks_exact_mut(6).enumerate() {
        let b = bands.get(i).copied().unwrap_or(HwBand {
            freq: FREQ_DISABLED,
            kind: 1,
            gain_db: 0.0,
            q: 1.414,
        });
        let freq_ok = b.freq == FREQ_DISABLED || (20..=20000).contains(&b.freq);
        if !freq_ok
            || !(1..=5).contains(&b.kind)
            || !(-10.0..=10.0).contains(&b.gain_db)
            || !(0.2..=10.0).contains(&b.q)
        {
            return Err(format!(
                "la banda de {} Hz no cabe en los auriculares: admiten ±10 dB y Q de 0.2 a 10",
                b.freq
            ));
        }
        out[..2].copy_from_slice(&b.freq.to_le_bytes());
        out[2] = b.kind;
        out[3] = ((b.gain_db + 10.0) * 2.0).round() as u8;
        out[4..].copy_from_slice(&((b.q * 1000.0).round() as u16).to_le_bytes());
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descodifica_estado_y_avisos() {
        assert_eq!(
            parse_event(&[0xb0, 3, 0, 87, 3, 100, 40, 0]),
            Some(Event::Status { online: true, battery: 87, charging: false, game: 100, chat: 40 })
        );
        assert_eq!(parse_event(&[0xb7, 55]), Some(Event::Battery(55)));
        assert_eq!(parse_event(&[0xb9, 2]), Some(Event::Online(false)));
        assert_eq!(parse_event(&[0xbb, 1]), Some(Event::Charging(true)));
        assert_eq!(parse_event(&[0x45, 100, 20]), Some(Event::ChatMix { game: 100, chat: 20 }));
        assert_eq!(parse_event(&[0xb0, 3]), None);
        assert_eq!(parse_event(&[]), None);
    }

    #[test]
    fn eq_ida_y_vuelta() {
        let bands = [
            HwBand { freq: 32, kind: 4, gain_db: 3.5, q: 0.707 },
            HwBand { freq: 16000, kind: 5, gain_db: -10.0, q: 10.0 },
        ];
        let raw = encode_bands(&bands).unwrap();
        assert_eq!(raw[..6], [32, 0, 4, 27, 0xc3, 0x02]);
        // Banda sin usar: 20001 Hz, pico, 0 dB, Q 1,414.
        assert_eq!(raw[12..18], [0x21, 0x4e, 1, 20, 0x86, 0x05]);

        let mut frame = vec![CMD_READ_AUDIO];
        frame.extend_from_slice(&raw);
        frame.extend_from_slice(&[15, 4, 1]);
        let s = AudioSettings::parse(&frame).unwrap();
        assert_eq!(s.bands(), bands);
        assert_eq!((s.mic_volume, s.sidetone, s.limiter), (15, 4, true));
        assert_eq!(eq_command_raw(&s.raw_bands)[1..], raw);
    }

    #[test]
    fn convierte_una_curva() {
        let mut c = Curve::from_gains([0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -4.0]);
        c.types[0] = Kind::HighPass;
        let bands = from_curve(&c);
        assert_eq!(bands.iter().map(|b| (b.freq, b.kind)).collect::<Vec<_>>(), [(32, 3), (125, 1), (16000, 5)]);
        assert!(encode_bands(&bands).is_ok());
    }

    #[test]
    fn rechaza_valores_fuera_de_rango() {
        let ok = HwBand { freq: 1000, kind: 1, gain_db: 0.0, q: 1.0 };
        assert!(encode_bands(&[HwBand { gain_db: 10.5, ..ok }]).is_err());
        assert!(encode_bands(&[HwBand { freq: 5, ..ok }]).is_err());
        assert!(encode_bands(&[HwBand { q: 0.1, ..ok }]).is_err());
        assert!(encode_bands(&[ok; 11]).is_err());
    }
}
