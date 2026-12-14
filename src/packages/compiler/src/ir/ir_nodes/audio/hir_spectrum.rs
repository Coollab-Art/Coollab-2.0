use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole};

/// `OpSpectrum` as an IrNode.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpSpectrum, no_default)]
pub struct HirSpectrum {
    pub label: Option<String>,
    pub sample_count: u32,
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
}

impl HirSpectrum {
    pub fn new(sample_count: u32) -> Self {
        hir_spectrum_with_pins!({
            label: None,
            sample_count,
        })
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirSpectrum => DtyBuffer<DtyNumber>, Spectrum);

/// `OpBandAmplitude` as an IrNode.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpBandAmplitude)]
pub struct HirBandAmplitude {
    pub label: Option<String>,
    pub spectrum: InputPin<DtyBuffer<DtyNumber>>,
    pub sample_rate: InputPin<DtyFrequency>,
    pub center: InputPin<DtyFrequency>,
    pub width_in_octaves: InputPin<DtyNumber>,
}

impl HirBandAmplitude {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirBandAmplitude => DtyNumber, BandAmplitude);

/// `OpSmoothedLevel` as an IrNode.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpSmoothedLevel)]
pub struct HirSmoothedLevel {
    pub label: Option<String>,
    pub amplitude: InputPin<DtyNumber>,
    pub previous: InputPin<DtyNumber>,
    pub floor_in_decibels: InputPin<DtyNumber>,
    #[hir_node(cpu_value_encodings)]
    pub attack: InputPin<DtyDuration>,
    #[hir_node(cpu_value_encodings)]
    pub release: InputPin<DtyDuration>,
    #[hir_node(inherited_role = InheritedRole::Clock(ClockRole::FrameDelta))]
    #[hir_node(cpu_value_encodings)]
    pub frame_delta: InputPin<DtyDuration>,
}

impl HirSmoothedLevel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirSmoothedLevel => DtyNumber, SmoothedLevel);

/// `OpSmoothedLevels` as an IrNode.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpSmoothedLevels)]
pub struct HirSmoothedLevels {
    pub label: Option<String>,
    pub amplitudes: InputPin<DtyBuffer<DtyNumber>>,
    pub previous: InputPin<DtyBuffer<DtyNumber>>,
    pub floor_in_decibels: InputPin<DtyNumber>,
    #[hir_node(cpu_value_encodings)]
    pub attack: InputPin<DtyDuration>,
    #[hir_node(cpu_value_encodings)]
    pub release: InputPin<DtyDuration>,
    #[hir_node(inherited_role = InheritedRole::Clock(ClockRole::FrameDelta))]
    #[hir_node(cpu_value_encodings)]
    pub frame_delta: InputPin<DtyDuration>,
}

impl HirSmoothedLevels {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirSmoothedLevels => DtyBuffer<DtyNumber>, SmoothedLevels);
