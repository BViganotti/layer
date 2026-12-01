//! Slicing pipeline and analysis.

pub mod job;
pub mod settings;

pub use job::{
    layer_area, layer_contours, run_job, run_job_with_progress, slice_with_printer, Analysis,
    JobError, JobLayer, JobTiming, MeshStats, SliceJob,
};
pub use settings::SliceSettings;
