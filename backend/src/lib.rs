/// Builds an SQL parameter list: `vals![id, "text", None::<i64>]`.
#[macro_export]
macro_rules! vals {
    ($($v:expr),* $(,)?) => { vec![$(sea_orm::Value::from($v)),*] };
}

pub mod app;
pub mod controllers;
pub mod initializers;
pub mod models;
