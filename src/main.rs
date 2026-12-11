//! Printer Control Center: run a Brother printer (built on a DCP-1610W) from a
//! phone's browser or from the terminal.
//!
//!     th3-pcc                     # the web app, on http://<this-computer>:8080
//!     th3-pcc print doc.pdf -c 2  # or any other subcommand: th3-pcc --help
//!
//! It drives the printer's own web pages (the same forms you'd fill in by hand),
//! so it can do what that page can and nothing more. The admin password is sent
//! with every settings call and never stored.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

mod api;
mod batch;
mod cli;
mod discover;
mod image;
mod jobs;
mod print;
mod printer;
mod scan;
mod wifi;
mod settings;
mod store;
#[cfg(test)]
mod tests;

use api::*;
use batch::*;
use discover::*;
use jobs::*;
use print::*;
use printer::*;
use scan::*;
use wifi::join_over_usb;
use settings::*;
use store::*;

fn main() {
    std::process::exit(cli::run(std::env::args_os()));
}
