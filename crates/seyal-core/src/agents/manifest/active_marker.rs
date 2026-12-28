#[derive(Clone, Debug)]
pub(crate) struct ActiveMarker(std::sync::Arc<()>);

impl ActiveMarker {
    pub(crate) fn fresh() -> Self {
        Self(std::sync::Arc::new(()))
    }
}

impl PartialEq for ActiveMarker {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ActiveMarker {}
