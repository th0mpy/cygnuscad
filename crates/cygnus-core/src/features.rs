//! Experimental features, off unless enabled with `--enable`.

use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Feature {
    Roof,
    InputDriverDbus,
    LazyUnion,
    VertexObjectRenderersIndexing,
    VectorSwizzle,
    DiscretizationByError,
    AiFeatures,
    PythonEngine,
}

pub const ALL: [(Feature, &str); 8] = [
    (Feature::Roof, "roof"),
    (Feature::InputDriverDbus, "input-driver-dbus"),
    (Feature::LazyUnion, "lazy-union"),
    (Feature::VertexObjectRenderersIndexing, "vertex-object-renderers-indexing"),
    (Feature::VectorSwizzle, "vector-swizzle"),
    (Feature::DiscretizationByError, "discretization-by-error"),
    (Feature::AiFeatures, "ai-features"),
    (Feature::PythonEngine, "python-engine"),
];

thread_local!(static ENABLED: Cell<u8> = const { Cell::new(0) });

impl Feature {
    pub fn enabled(self) -> bool {
        ENABLED.with(Cell::get) & (1 << self as u8) != 0
    }

    pub fn enable(self, on: bool) {
        let bit = 1 << self as u8;
        ENABLED.with(|e| e.set(if on { e.get() | bit } else { e.get() & !bit }));
    }

    pub fn by_name(name: &str) -> Option<Feature> {
        ALL.iter().find(|f| f.1 == name).map(|f| f.0)
    }
}
