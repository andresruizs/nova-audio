use crate::{Effect, Smooth};
use nnnoiseless::DenoiseState;

const FRAME: usize = DenoiseState::FRAME_SIZE;
/// RNNoise espera muestras con la escala de 16 bits.
const SCALE: f32 = 32768.0;

/// Reducción de ruido del micro con RNNoise. Añade 10 ms mientras está activa y, apagada,
/// ni retrasa ni gasta. Solo funciona a 48 kHz; a otra frecuencia deja pasar el sonido.
pub struct Denoise {
    state: Box<DenoiseState<'static>>,
    supported: bool,
    input: [f32; FRAME],
    output: [f32; FRAME],
    position: usize,
    wet: Smooth,
}

impl Effect for Denoise {
    const LABEL: &'static str = "nova_denoise";
    const INPUTS: &'static [&'static str] = &["In"];
    const OUTPUTS: &'static [&'static str] = &["Out"];
    const CONTROLS: &'static [&'static str] = &["Enabled"];

    fn new(rate: f32) -> Self {
        Self {
            state: DenoiseState::new(),
            supported: rate == 48000.0,
            input: [0.0; FRAME],
            output: [0.0; FRAME],
            position: 0,
            wet: Smooth::new(0.0, rate),
        }
    }

    fn run(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], controls: &[f32]) {
        let target = if controls[0] > 0.5 && self.supported { 1.0 } else { 0.0 };
        if target == 0.0 && self.wet.is_at(0.0) {
            outputs[0].copy_from_slice(inputs[0]);
            return;
        }
        for (x, y) in inputs[0].iter().zip(outputs[0].iter_mut()) {
            let clean = self.output[self.position] / SCALE;
            self.input[self.position] = x * SCALE;
            self.position += 1;
            if self.position == FRAME {
                self.position = 0;
                self.state.process_frame(&mut self.output, &self.input);
            }
            let wet = self.wet.next(target);
            *y = x * (1.0 - wet) + clean * wet;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ruido repetible como el de un ventilador, a unos -40 dBFS.
    fn noise(n: usize) -> Vec<f32> {
        let (mut s, mut low) = (1u32, 0.0);
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                low += ((s as f32 / u32::MAX as f32 - 0.5) * 0.2 - low) * 0.05;
                low
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn quita_el_ruido_solo_cuando_esta_activa() {
        let input = noise(96000);
        let mut output = vec![0.0; input.len()];
        let mut d = Denoise::new(48000.0);
        d.run(&[&input], &mut [&mut output], &[0.0]);
        assert_eq!(input, output);
        // En bloques que no coinciden con el tamaño de RNNoise.
        for (i, o) in input.chunks(1000).zip(output.chunks_mut(1000)) {
            d.run(&[i], &mut [o], &[1.0]);
        }
        assert!(rms(&output[48000..]) < rms(&input) / 10.0, "{}", rms(&output[48000..]));
    }
}
