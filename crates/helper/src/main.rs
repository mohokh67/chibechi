//! The Helper: a launch daemon that answers the ChiBeChi app. It has no UI,
//! no network access and writes no files.

fn main() {
    chibechi_helper::server::run()
}
