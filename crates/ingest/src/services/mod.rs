//! Pure image processing; storage and durable job execution are separate G tasks.
pub mod image_pipeline;

pub mod cover_jobs;
pub mod cover_worker;

pub mod book_metadata;
pub mod panda_admin_test;
pub mod panda_inbox;
