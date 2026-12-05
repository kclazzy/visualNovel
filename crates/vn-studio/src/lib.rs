//! Visual Novel Studio — редактор визуальных новелл.
pub mod ai;
pub mod ai_panel;
pub mod app;
pub mod config;
mod elements;
mod single_model;
pub mod extra;
pub mod graph;
pub mod history;
pub mod lanserve;
pub mod left;
pub mod ops;
pub mod props;
pub mod production;
pub mod routes;
pub mod instructions;
mod routes_ui;
mod production_ui;
pub mod stage;
pub mod timeline;
pub mod update;
pub mod widgets;

pub use app::Studio;
mod coverage;
pub mod manuscript;
pub mod references;

pub mod frames;
mod stage_import;

mod release_report;
