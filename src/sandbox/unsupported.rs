use std::io;

pub(super) fn engage() -> io::Result<()> {
    logging::warn!(
        target: "sandbox",
        "no browser sandbox on {}: run untrusted pages on Linux",
        std::env::consts::OS
    );
    Ok(())
}
