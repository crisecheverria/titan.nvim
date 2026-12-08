//! The browser pane's logic without a web view: which pages it won't show
//! (sign-in), what the address field makes of typing, the scripts the tools
//! run in a page, and the tools' answers. The web view itself is the app's
//! (`titan-app/src/browser`).

pub mod address;
pub mod scripts;
pub mod sign_in;
pub mod tools;
