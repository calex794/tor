//! SQLx repositories owned by G.
pub mod postgres;
pub mod uploads;

#[cfg(feature = "s3")]
pub mod s3;
