use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::ops::RangeInclusive;

pub const BANDS: usize = 10;
pub const GAIN_RANGE: RangeInclusive<f32> = -12.0..=12.0;
pub const FREQ_RANGE: RangeInclusive<f32> = 20.0..=20000.0;
pub const Q_RANGE: RangeInclusive<f32> = 0.1..=10.0;

/// Frecuencia de muestreo de los canales. Los coeficientes dependen de ella.
pub const RATE: u32 = 48000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Peak,
    LowShelf,
    HighShelf,
    /// Deja pasar los graves; ignora la ganancia.
    LowPass,
    /// Deja pasar los agudos; ignora la ganancia.
    HighPass,
}

impl Kind {
    pub const ALL: [Self; 5] =
        [Self::Peak, Self::LowShelf, Self::HighShelf, Self::LowPass, Self::HighPass];

    pub fn uses_gain(self) -> bool {
        !matches!(self, Self::LowPass | Self::HighPass)
    }
}

/// Una curva completa.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curve {
    pub gains: [f32; BANDS],
    #[serde(default = "default_freqs")]
    pub freqs: [f32; BANDS],
    #[serde(default = "default_q")]
    pub q: [f32; BANDS],
    #[serde(default = "default_types")]
    pub types: [Kind; BANDS],
}

fn default_freqs() -> [f32; BANDS] {
    [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0]
}

fn default_q() -> [f32; BANDS] {
    [1.0; BANDS]
}

fn default_types() -> [Kind; BANDS] {
    let mut types = [Kind::Peak; BANDS];
    types[0] = Kind::LowShelf;
    types[BANDS - 1] = Kind::HighShelf;
    types
}

impl Default for Curve {
    fn default() -> Self {
        Self::from_gains([0.0; BANDS])
    }
}

impl Curve {
    pub fn from_gains(gains: [f32; BANDS]) -> Self {
        Self { gains, freqs: default_freqs(), q: default_q(), types: default_types() }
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
            return Err("Q va de 0.1 a 10".into());
        }
        Ok(())
    }

    /// Atenuación previa para que los realces no saturen, según la suma real de las bandas.
    pub fn preamp(&self) -> f32 {
        let octaves = (f64::from(*FREQ_RANGE.end()) / f64::from(*FREQ_RANGE.start())).log2();
        let max = (0..=200)
            .map(|i| self.response(f64::from(*FREQ_RANGE.start()) * 2f64.powf(octaves * f64::from(i) / 200.0)))
            .fold(0.0, f64::max);
        10f64.powf(-max / 20.0) as f32
    }

    /// Ganancia total en dB a una frecuencia, sin la atenuación previa.
    pub fn response(&self, freq: f64) -> f64 {
        let w = 2.0 * PI * freq / f64::from(RATE);
        // |c0 + c1·z⁻¹ + c2·z⁻²|² sobre la circunferencia unidad.
        let power = |c: &[f64]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            // Un paso alto vale 0 en continua: el suelo evita un -infinito.
            (re * re + im * im).max(1e-12)
        };
        (0..BANDS)
            .map(|i| {
                let c = self.coefficients(i);
                10.0 * (power(&c[..3]) / power(&c[3..])).log10()
            })
            .sum()
    }

    /// Filtro de una banda como `[b0, b1, b2, a0, a1, a2]`, con `a0` = 1.
    pub fn coefficients(&self, band: usize) -> [f64; 6] {
        let a = 10f64.powf(f64::from(self.gains[band]) / 40.0);
        let w0 = 2.0 * PI * f64::from(self.freqs[band]) / f64::from(RATE);
        let alpha = w0.sin() / (2.0 * f64::from(self.q[band]));
        let k = w0.cos();
        let (p, m, k2) = (a + 1.0, a - 1.0, 2.0 * a.sqrt() * alpha);
        let c = match self.types[band] {
            Kind::Peak => {
                [1.0 + alpha * a, -2.0 * k, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * k, 1.0 - alpha / a]
            }
            Kind::LowShelf => [
                a * (p - m * k + k2),
                2.0 * a * (m - p * k),
                a * (p - m * k - k2),
                p + m * k + k2,
                -2.0 * (m + p * k),
                p + m * k - k2,
            ],
            Kind::HighShelf => [
                a * (p + m * k + k2),
                -2.0 * a * (m + p * k),
                a * (p + m * k - k2),
                p - m * k + k2,
                2.0 * (m - p * k),
                p - m * k - k2,
            ],
            Kind::LowPass => {
                let b = (1.0 - k) / 2.0;
                [b, 2.0 * b, b, 1.0 + alpha, -2.0 * k, 1.0 - alpha]
            }
            Kind::HighPass => {
                let b = (1.0 + k) / 2.0;
                [b, -2.0 * b, b, 1.0 + alpha, -2.0 * k, 1.0 - alpha]
            }
        };
        c.map(|v| v / c[3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 0.1, "{a} ≠ {b}");
    }

    #[test]
    fn la_atenuacion_compensa_la_suma_de_los_realces() {
        assert_eq!(Curve::default().preamp(), 1.0);
        assert!(Curve::from_gains([-6.0; 10]).preamp() > 0.99);
        let mut one = Curve::default();
        one.gains[5] = 6.0;
        near(f64::from(one.preamp().log10() * 20.0), -6.0);
        // Dos bandas vecinas suman más que cada una por separado.
        one.gains[6] = 6.0;
        assert!(one.preamp().log10() * 20.0 < -7.0);
    }

    #[test]
    fn la_respuesta_coincide_con_cada_tipo_de_banda() {
        near(Curve::default().response(1000.0), 0.0);
        let one = |kind, gain: f32| {
            let mut c = Curve::default();
            (c.types[5], c.gains[5]) = (kind, gain);
            c
        };
        near(one(Kind::Peak, 6.0).response(1000.0), 6.0);
        near(one(Kind::Peak, 6.0).response(20.0), 0.0);
        near(one(Kind::LowShelf, -8.0).response(20.0), -8.0);
        near(one(Kind::LowShelf, -8.0).response(20000.0), 0.0);
        near(one(Kind::HighShelf, 4.0).response(20000.0), 4.0);
        near(one(Kind::LowPass, 0.0).response(20.0), 0.0);
        assert!(one(Kind::LowPass, 0.0).response(16000.0) < -40.0);
        assert!(one(Kind::HighPass, 0.0).response(50.0) < -40.0);
        near(one(Kind::HighPass, 0.0).response(20000.0), 0.0);
    }
}
