//! kurisupdf 库入口：暴露可复用的模块供单元测试与示例使用。

pub mod annotations;
pub mod assets;
pub mod form;
pub mod geometry;
pub mod graypdf;
pub mod instance;
pub mod layout;
pub mod mem;
pub mod pagecache;
pub mod pdfcrypt;
pub mod pdfguard;
pub mod pdfffi;
pub mod pdfedit;
pub mod pdfcjk;
pub mod pdfwrite;
pub mod prefs;
pub mod print;
pub mod regioncache;
pub mod render;
pub mod snap;
pub mod softrender;
pub mod symbols;
mod symbols_yq;
pub mod docimport;
pub mod textexport;
pub mod textlayer;
