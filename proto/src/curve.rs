use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::ops::RangeInclusive;

pub const BANDS: usize = 10;
pub const GAIN_RANGE: RangeInclusive<f32> = -12.0..=12.0;
pub const FREQ_RANGE: RangeInclusive<f32> = 20.0..=20000.0;
pub const Q_RANGE: RangeInclusive<f32> = 0.2..=10.0;

const RATE: f64 = 48000.0;

/// Una curva completa. El tipo de cada banda es fijo: estante grave, 8 picos y estante agudo.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curve {
    pub gains: [f32; BANDS],
    #[serde(default = "default_freqs")]
    pub freqs: [f32; BANDS],
    #[serde(default = "default_q")]
    pub q: [f32; BANDS],
}

fn default_freqs() -> [f32; BANDS] {
    [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0]
}

fn default_q() -> [f32; BANDS] {
    [1.0; BANDS]
}

impl Default for Curve {
    fn default() -> Self {
        Self::from_gains([0.0; BANDS])
    }
}

impl Curve {
    pub fn from_gains(gains: [f32; BANDS]) -> Self {
        Self { gains, freqs: default_freqs(), q: default_q() }
    }

    pub fn check(&self) -> Result<(), String> {
        let within = |values: &[f32], range: RangeInclusive<f32>| values.iter().all(|v| range.contains(v));
        if !within(&self.gains, GAIN_RANGE) {
            return Err("las ganancias van de -12 a 12 dB".into());
        }
        if !within(&self.freqs, FREQ_RANGE) {
            return Err("las frecuencias van de 20 a 20000 Hz".into());
        }
        if !within(&self.q, Q_RANGE) {
            return Err("Q va de 0.2 a 10".into());
        }
        Ok(())
    }

    /// Atenuación previa para que los realces no saturen.
    pub fn preamp(&self) -> f32 {
        let max = self.gains.iter().copied().fold(0.0, f32::max);
        10f32.powf(-max / 20.0)
    }

    /// Ganancia total en dB a una frecuencia, sin la atenuación previa.
    /// Usa las mismas fórmulas que los filtros de PipeWire.
    pub fn response(&self, freq: f64) -> f64 {
        (0..BANDS).map(|i| self.band_response(i, freq)).sum()
    }

    fn band_response(&self, i: usize, freq: f64) -> f64 {
        let a = 10f64.powf(f64::from(self.gains[i]) / 40.0);
        let w0 = 2.0 * PI * f64::from(self.freqs[i]) / RATE;
        let alpha = w0.sin() / (2.0 * f64::from(self.q[i]));
        let k = w0.cos();
        let (p, m, k2) = (a + 1.0, a - 1.0, 2.0 * a.sqrt() * alpha);
        let (num, den) = match i {
            0 => (
                [a * (p - m * k + k2), 2.0 * a * (m - p * k), a * (p - m * k - k2)],
                [p + m * k + k2, -2.0 * (m + p * k), p + m * k - k2],
            ),
            9 => (
                [a * (p + m * k + k2), -2.0 * a * (m + p * k), a * (p + m * k - k2)],
                [p - m * k + k2, 2.0 * (m - p * k), p - m * k - k2],
            ),
            _ => (
                [1.0 + alpha * a, -2.0 * k, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * k, 1.0 - alpha / a],
            ),
        };
        let w = 2.0 * PI * freq / RATE;
        // |c0 + c1·z⁻¹ + c2·z⁻²|² sobre la circunferencia unidad.
        let power = |c: [f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re * re + im * im
        };
        10.0 * (power(num) / power(den)).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_atenuacion_compensa_el_mayor_realce() {
        assert_eq!(Curve::default().preamp(), 1.0);
        assert_eq!(Curve::from_gains([-6.0; 10]).preamp(), 1.0);
        assert!((Curve::from_gains([5.0; 10]).preamp() - 0.562).abs() < 0.001);
    }

    #[test]
    fn la_respuesta_coincide_con_cada_tipo_de_banda() {
        assert_eq!(Curve::default().response(1000.0), 0.0);
        let one = |i: usize, g: f32| {
            let mut c = Curve::default();
            c.gains[i] = g;
            c
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.1, "{a} ≠ {b}");
        near(one(5, 6.0).response(1000.0), 6.0);
        near(one(5, 6.0).response(20.0), 0.0);
        near(one(0, -8.0).response(1.0), -8.0);
        near(one(0, -8.0).response(10000.0), 0.0);
        near(one(9, 4.0).response(23999.0), 4.0);
        near(one(9, 4.0).response(100.0), 0.0);
    }
}
