#[macro_export]
macro_rules! vals {
	($($v:expr),* $(,)?) => { vec![$(sea_orm::Value::from($v)),*] };
}

pub mod app;
pub mod config;
pub mod controllers;
pub mod initializers;
pub mod migration;
pub mod models;
