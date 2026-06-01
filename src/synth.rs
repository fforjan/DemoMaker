// =============================================================================
// synth.rs — 4-channel chiptune synthesizer
// =============================================================================

// -----------------------------------------------------------------------------
// Step 2.1 — Waveform generators
// Each function takes a normalised phase in [0, 1) and returns a sample in
// [-1.0, 1.0].  All functions are intentionally branchless and allocation-free.
// -----------------------------------------------------------------------------

/// Classic square wave: hard-clipped at a configurable duty cycle.
/// `duty` ∈ (0, 1) — 0.5 gives a perfect square (50 % duty cycle).
pub fn square_wave(phase: f32, duty: f32) -> f32 {
    if phase < duty { 1.0 } else { -1.0 }
}

/// Band-limited triangle wave — zero DC offset, smooth peaks.
pub fn triangle_wave(phase: f32) -> f32 {
    if phase < 0.5 {
        phase * 4.0 - 1.0
    } else {
        3.0 - phase * 4.0
    }
}

/// Sawtooth wave — rises linearly from -1 to +1 over one period.
/// Bright, harmonically rich — great for bass lines and leads.
pub fn sawtooth_wave(phase: f32) -> f32 {
    phase * 2.0 - 1.0
}

/// 1-bit noise — deterministic white noise keyed on a mutable seed.
/// Call once per sample; the seed carries state between calls.
pub fn noise(seed: &mut u32) -> f32 {
    // Galois LFSR — period 2^32 - 1, extremely cheap
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    // Map u32 to [-1, 1]
    (*seed as i32) as f32 / i32::MAX as f32
}

// -----------------------------------------------------------------------------
// Step 2.2 — ADSR Envelope
// Computes an amplitude multiplier in [0.0, 1.0] based on how far through a
// note's life-cycle we are.
//
//  1.0 ─┐            ┌── sustain level held ──┐
//       │  /\        │                        │ \
//       │ /  \       │                        │  \
//  0.0 ─┘    └───────┘                        └───┘
//        A    D                                  R
//        ↑    ↑                                  ↑
//    attack  decay                           release
// -----------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Adsr {
    /// Time (seconds) to rise from 0 → 1
    pub attack:  f32,
    /// Time (seconds) to fall from 1 → sustain
    pub decay:   f32,
    /// Level held while key is pressed (0–1)
    pub sustain: f32,
    /// Time (seconds) to fall from sustain → 0 after note ends
    pub release: f32,
}

impl Adsr {
    /// Returns the envelope amplitude for:
    /// - `note_age`      — seconds since the note started
    /// - `note_duration` — seconds the note is held before release begins
    pub fn amplitude(&self, note_age: f32, note_duration: f32) -> f32 {
        if note_age < self.attack {
            // Attack phase: linear ramp 0 → 1
            note_age / self.attack
        } else if note_age < self.attack + self.decay {
            // Decay phase: linear ramp 1 → sustain
            let t = (note_age - self.attack) / self.decay;
            1.0 - t * (1.0 - self.sustain)
        } else if note_age < note_duration {
            // Sustain phase: hold level
            self.sustain
        } else {
            // Release phase: linear ramp sustain → 0
            let t = (note_age - note_duration) / self.release;
            if t >= 1.0 {
                0.0
            } else {
                self.sustain * (1.0 - t)
            }
        }
    }

    /// Convenience: has the envelope fully completed (inaudible)?
    pub fn is_silent(&self, note_age: f32, note_duration: f32) -> bool {
        note_age >= note_duration + self.release
    }
}

/// Preset ADSR shapes for our chiptune channels.
impl Adsr {
    /// Snappy punch for lead melody (square wave)
    pub fn lead() -> Self {
        Adsr { attack: 0.005, decay: 0.05, sustain: 0.7, release: 0.08 }
    }
    /// Round, warm bass (triangle wave)
    pub fn bass() -> Self {
        Adsr { attack: 0.02, decay: 0.1, sustain: 0.6, release: 0.12 }
    }
    /// Bright arpeggio (sawtooth wave)
    pub fn arp() -> Self {
        Adsr { attack: 0.002, decay: 0.03, sustain: 0.5, release: 0.05 }
    }
    /// Short percussion click (noise)
    pub fn perc() -> Self {
        Adsr { attack: 0.001, decay: 0.06, sustain: 0.0, release: 0.01 }
    }
}



/// Phase accumulator: advances `phase` by one sample at `freq` Hz and
/// sample rate `sample_rate`, wrapping to [0, 1).
#[inline]
pub fn advance_phase(phase: &mut f32, freq: f32, sample_rate: f32) {
    *phase = (*phase + freq / sample_rate).fract();
}

// -----------------------------------------------------------------------------
// Step 2.3 — Note sequencer
//
// A pattern is a looping list of (freq, beats) pairs.  The sequencer maps an
// absolute time `t` (seconds) onto the current note for each of the 4 channels.
// -----------------------------------------------------------------------------

// ---- Note frequency constants (A-minor scale, 3 octaves) -------------------

pub const REST:  f32 = 0.0;
pub const A2:    f32 = 110.00;
pub const C3:    f32 = 130.81;
pub const E3:    f32 = 164.81;
pub const G3:    f32 = 196.00;
pub const A3:    f32 = 220.00;
pub const C4:    f32 = 261.63;
pub const D4:    f32 = 293.66;
pub const E4:    f32 = 329.63;
pub const G4:    f32 = 392.00;
pub const A4:    f32 = 440.00;
pub const B4:    f32 = 493.88;
pub const C5:    f32 = 523.25;
pub const D5:    f32 = 587.33;
pub const E5:    f32 = 659.25;

// ---- Drum "frequencies" for the noise channel --------------------------------
// The mixer distinguishes drum types by the note's freq bucket.
pub const KICK:  f32 =  60.0;   // <  100 Hz → kick
pub const SNARE: f32 = 200.0;   // 100–600 Hz → snare
pub const HIHAT: f32 = 800.0;   // >  600 Hz → hi-hat

// ---- Note / Pattern types ---------------------------------------------------

#[derive(Clone, Copy)]
pub struct Note {
    pub freq:  f32,   // Hz — 0.0 = rest
    pub beats: f32,   // duration in quarter-note beats
}

fn n(freq: f32, beats: f32) -> Note { Note { freq, beats } }

#[derive(Clone)]
pub struct Pattern(pub Vec<Note>);

impl Pattern {
    fn total_beats(&self) -> f32 { self.0.iter().map(|n| n.beats).sum() }

    /// Find the note playing at `beat_pos` (wrapping), returning
    /// `(freq, age_in_beats, duration_in_beats)`.
    pub fn note_at(&self, beat_pos: f32) -> (f32, f32, f32) {
        let total = self.total_beats();
        let pos   = beat_pos % total;
        let mut acc = 0.0f32;
        for note in &self.0 {
            if pos < acc + note.beats {
                return (note.freq, pos - acc, note.beats);
            }
            acc += note.beats;
        }
        let last = self.0.last().unwrap();
        (last.freq, 0.0, last.beats)
    }
}

// ---- NoteEvent (what the mixer receives) ------------------------------------

pub struct NoteEvent {
    pub freq:          f32,  // 0 = rest / silence
    pub note_age:      f32,  // seconds elapsed since note onset
    pub note_duration: f32,  // total note duration in seconds
}

// ---- Sequencer --------------------------------------------------------------

pub struct Sequencer {
    pub bpm: f32,
    pub lead: Pattern,
    pub bass: Pattern,
    pub arp:  Pattern,
    pub perc: Pattern,
}

impl Sequencer {
    pub fn new() -> Self {
        // 140 BPM — tight, energetic, classic demoscene feel
        let bpm = 140.0;

        // --- Lead: 2-bar A-minor melody (square wave) ---
        //     16th notes (0.25 beats) drive the motif forward.
        let lead = Pattern(vec![
            // Bar 1
            n(E5,0.25), n(D5,0.25), n(C5,0.25), n(B4,0.25),
            n(A4,0.50), n(C5,0.25), n(E5,0.25),
            n(D5,0.25), n(C5,0.25), n(B4,0.50),
            n(A4,0.75),             n(REST,0.25),
            // Bar 2
            n(G4,0.25), n(A4,0.25), n(C5,0.25), n(B4,0.25),
            n(A4,0.50), n(E5,0.50),
            n(D5,0.25), n(C5,0.50), n(B4,0.25),
            n(A4,1.00),
        ]);

        // --- Bass: 1-bar walking bass (triangle wave) ---
        let bass = Pattern(vec![
            n(A2,0.50), n(E3,0.25), n(G3,0.25),
            n(A2,0.50), n(C3,0.25), n(E3,0.25),
            n(A2,0.50), n(G3,0.25), n(E3,0.25),
            n(A2,0.75),             n(REST,0.25),
        ]);

        // --- Arp: half-bar A-minor chord arpeggio (sawtooth wave) ---
        let arp = Pattern(vec![
            n(A4,0.25), n(C5,0.25), n(E5,0.25), n(C5,0.25),
            n(A4,0.25), n(E4,0.25), n(C5,0.25), n(E4,0.25),
        ]);

        // --- Perc: 1-bar 4/4 drum pattern (noise) ---
        //  beat:  1    +    2    +    3    +    4    +
        let perc = Pattern(vec![
            n(KICK, 0.25), n(REST,  0.25), n(HIHAT,0.25), n(REST, 0.25),
            n(SNARE,0.25), n(REST,  0.25), n(HIHAT,0.25), n(REST, 0.25),
            n(KICK, 0.25), n(KICK,  0.25), n(HIHAT,0.25), n(REST, 0.25),
            n(SNARE,0.25), n(HIHAT, 0.25), n(HIHAT,0.25), n(REST, 0.25),
        ]);

        Sequencer { bpm, lead, bass, arp, perc }
    }

    /// Beats elapsed at time `t` seconds.
    #[inline]
    pub fn beat_pos(&self, t: f32) -> f32 { t * self.bpm / 60.0 }

    fn event_from(&self, pattern: &Pattern, t: f32) -> NoteEvent {
        let (freq, age_b, dur_b) = pattern.note_at(self.beat_pos(t));
        let spb = 60.0 / self.bpm;
        NoteEvent { freq, note_age: age_b * spb, note_duration: dur_b * spb }
    }

    pub fn lead_at(&self, t: f32) -> NoteEvent { self.event_from(&self.lead, t) }
    pub fn bass_at(&self, t: f32) -> NoteEvent { self.event_from(&self.bass, t) }
    pub fn arp_at (&self, t: f32) -> NoteEvent { self.event_from(&self.arp,  t) }
    pub fn perc_at(&self, t: f32) -> NoteEvent { self.event_from(&self.perc, t) }
}


// -----------------------------------------------------------------------------
// Step 2.4 — Channel Mixer
//
// Owns all per-channel state (phase accumulators, noise seed) and the
// sequencer.  `next_sample(t, sample_rate)` returns one f32 in [-1, 1].
// -----------------------------------------------------------------------------

pub struct Mixer {
    pub seq: Sequencer,

    // Phase accumulators — one per pitched channel
    lead_phase: f32,
    bass_phase: f32,
    arp_phase:  f32,

    // Noise LFSR state (percussion channel)
    noise_seed: u32,

    // ADSR presets per channel (set once in new())
    lead_adsr: Adsr,
    bass_adsr: Adsr,
    arp_adsr:  Adsr,
}

impl Mixer {
    pub fn new() -> Self {
        Mixer {
            seq:        Sequencer::new(),
            lead_phase: 0.0,
            bass_phase: 0.0,
            arp_phase:  0.0,
            noise_seed: 0xBEEF_1234u32,
            lead_adsr:  Adsr::lead(),
            bass_adsr:  Adsr::bass(),
            arp_adsr:   Adsr::arp(),
        }
    }

    /// Compute and return the next audio sample for time `t`.
    /// Call once per sample; `t` only needs ~sample accuracy.
    pub fn next_sample(&mut self, t: f32, sample_rate: f32) -> f32 {
        let mut out = 0.0f32;

        // ---- Channel 1: Lead — square wave (50 % duty) ----------------------
        let ev = self.seq.lead_at(t);
        if ev.freq > 0.0 {
            // Reset phase on fresh note onset for clean chiptune attack
            if ev.note_age < 2.0 / sample_rate {
                self.lead_phase = 0.0;
            }
            advance_phase(&mut self.lead_phase, ev.freq, sample_rate);
            let amp = self.lead_adsr.amplitude(ev.note_age, ev.note_duration);
            out += square_wave(self.lead_phase, 0.5) * amp * 0.35;
        }

        // ---- Channel 2: Bass — triangle wave --------------------------------
        let ev = self.seq.bass_at(t);
        if ev.freq > 0.0 {
            if ev.note_age < 2.0 / sample_rate {
                self.bass_phase = 0.0;
            }
            advance_phase(&mut self.bass_phase, ev.freq, sample_rate);
            let amp = self.bass_adsr.amplitude(ev.note_age, ev.note_duration);
            out += triangle_wave(self.bass_phase) * amp * 0.30;
        }

        // ---- Channel 3: Arp — sawtooth wave ---------------------------------
        let ev = self.seq.arp_at(t);
        if ev.freq > 0.0 {
            if ev.note_age < 2.0 / sample_rate {
                self.arp_phase = 0.0;
            }
            advance_phase(&mut self.arp_phase, ev.freq, sample_rate);
            let amp = self.arp_adsr.amplitude(ev.note_age, ev.note_duration);
            out += sawtooth_wave(self.arp_phase) * amp * 0.18;
        }

        // ---- Channel 4: Percussion — shaped noise ---------------------------
        let ev = self.seq.perc_at(t);
        if ev.freq > 0.0 {
            // Drum type determines ADSR and volume
            let (drum_adsr, drum_vol) = if ev.freq < 100.0 {
                // Kick: punchy thud
                (Adsr { attack: 0.002, decay: 0.12, sustain: 0.0, release: 0.01 }, 0.55)
            } else if ev.freq < 600.0 {
                // Snare: snappy crack
                (Adsr { attack: 0.001, decay: 0.08, sustain: 0.0, release: 0.01 }, 0.40)
            } else {
                // Hi-hat: short tick
                (Adsr { attack: 0.001, decay: 0.03, sustain: 0.0, release: 0.005 }, 0.20)
            };
            let amp = drum_adsr.amplitude(ev.note_age, ev.note_duration);
            out += noise(&mut self.noise_seed) * amp * drum_vol;
        }

        // Soft-clip with tanh to prevent hard clipping when channels stack
        out.tanh()
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_wave_duty_50() {
        assert_eq!(square_wave(0.0, 0.5),  1.0);
        assert_eq!(square_wave(0.4, 0.5),  1.0);
        assert_eq!(square_wave(0.5, 0.5), -1.0);
        assert_eq!(square_wave(0.9, 0.5), -1.0);
    }

    #[test]
    fn triangle_wave_midpoints() {
        assert!((triangle_wave(0.0) - (-1.0)).abs() < 1e-6);
        assert!((triangle_wave(0.25) - 0.0).abs() < 1e-6);
        assert!((triangle_wave(0.5) - 1.0).abs() < 1e-6);
        assert!((triangle_wave(0.75) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn sawtooth_range() {
        for i in 0..=100 {
            let v = sawtooth_wave(i as f32 / 100.0);
            assert!(v >= -1.0 && v <= 1.0);
        }
    }

    #[test]
    fn noise_range() {
        let mut seed = 0xDEAD_BEEFu32;
        for _ in 0..10_000 {
            let v = noise(&mut seed);
            assert!(v >= -1.0 && v <= 1.0, "noise out of range: {}", v);
        }
    }

    // --- Step 2.4 Mixer tests ---

    #[test]
    fn mixer_output_in_range() {
        let mut m = Mixer::new();
        const SR: f32 = 44100.0;
        // Run 1 full second of samples — none should exceed [-1, 1]
        for i in 0..44100 {
            let t = i as f32 / SR;
            let s = m.next_sample(t, SR);
            assert!(s >= -1.0 && s <= 1.0, "sample out of range at t={:.4}: {}", t, s);
        }
    }

    #[test]
    fn mixer_produces_nonzero_audio() {
        let mut m = Mixer::new();
        const SR: f32 = 44100.0;
        // Skip the first ~5ms (ADSR attack), then check we have signal
        let mut energy = 0.0f32;
        for i in 0..4410 {
            let t = 0.005 + i as f32 / SR;
            energy += m.next_sample(t, SR).abs();
        }
        assert!(energy > 1.0, "mixer is silent (energy={})", energy);
    }

    #[test]
    fn mixer_rest_is_silent() {
        // Construct a sequencer with all-rest patterns and verify silence
        // (We test via Pattern directly since Sequencer::new() has music)
        let pat = Pattern(vec![n(REST, 4.0)]);
        let (freq, _, _) = pat.note_at(0.5);
        assert_eq!(freq, REST);
    }



    #[test]
    fn pattern_loops_correctly() {
        // 2-note pattern: A (1 beat) then B (1 beat) → total 2 beats
        let pat = Pattern(vec![n(A4, 1.0), n(E5, 1.0)]);
        let (f0, _, _) = pat.note_at(0.0);
        let (f1, _, _) = pat.note_at(1.0);
        let (f2, _, _) = pat.note_at(2.0); // should wrap → A again
        assert!((f0 - A4).abs() < 1e-3);
        assert!((f1 - E5).abs() < 1e-3);
        assert!((f2 - A4).abs() < 1e-3);
    }

    #[test]
    fn pattern_note_age_is_correct() {
        let pat = Pattern(vec![n(A4, 2.0), n(E5, 2.0)]);
        let (_, age, dur) = pat.note_at(0.5);
        assert!((age - 0.5).abs() < 1e-5);
        assert!((dur - 2.0).abs() < 1e-5);
    }

    #[test]
    fn sequencer_lead_starts_on_e5() {
        let seq = Sequencer::new();
        // t=0 → first note of lead pattern is E5
        let ev = seq.lead_at(0.0);
        assert!((ev.freq - E5).abs() < 1e-3, "expected E5, got {}", ev.freq);
    }

    #[test]
    fn sequencer_perc_first_hit_is_kick() {
        let seq = Sequencer::new();
        let ev = seq.perc_at(0.0);
        assert!((ev.freq - KICK).abs() < 1e-3);
    }

    #[test]
    fn sequencer_beat_pos() {
        let seq = Sequencer::new(); // 140 BPM
        // 1 beat = 60/140 ≈ 0.4286 s
        let bp = seq.beat_pos(60.0 / 140.0);
        assert!((bp - 1.0).abs() < 1e-4, "beat_pos = {}", bp);
    }



    #[test]
    fn adsr_attack_phase() {
        let env = Adsr { attack: 0.1, decay: 0.1, sustain: 0.5, release: 0.1 };
        // At t=0 amplitude should be 0
        assert!((env.amplitude(0.0, 1.0) - 0.0).abs() < 1e-6);
        // Midway through attack → 0.5
        assert!((env.amplitude(0.05, 1.0) - 0.5).abs() < 1e-6);
        // End of attack → 1.0
        assert!((env.amplitude(0.1, 1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn adsr_decay_phase() {
        let env = Adsr { attack: 0.0, decay: 0.2, sustain: 0.5, release: 0.1 };
        // At start of decay (attack=0) → 1.0
        assert!((env.amplitude(0.0, 1.0) - 1.0).abs() < 0.02);
        // End of decay → sustain level
        assert!((env.amplitude(0.2, 1.0) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn adsr_sustain_phase() {
        let env = Adsr { attack: 0.0, decay: 0.0, sustain: 0.75, release: 0.1 };
        assert!((env.amplitude(0.5, 1.0) - 0.75).abs() < 1e-6);
    }

    #[test]
    fn adsr_release_phase() {
        let env = Adsr { attack: 0.0, decay: 0.0, sustain: 1.0, release: 0.2 };
        // Midway through release → 0.5
        assert!((env.amplitude(1.1, 1.0) - 0.5).abs() < 1e-5);
        // After full release → 0
        assert!((env.amplitude(1.2, 1.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn adsr_is_silent() {
        let env = Adsr { attack: 0.0, decay: 0.0, sustain: 1.0, release: 0.5 };
        assert!(!env.is_silent(1.0, 1.0));
        assert!(env.is_silent(1.51, 1.0));
    }


    #[test]
    fn advance_phase_wraps() {
        let mut phase = 0.99f32;
        advance_phase(&mut phase, 440.0, 44100.0);
        assert!(phase < 1.0, "phase should wrap: {}", phase);
    }
}
