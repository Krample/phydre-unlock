//! The USB side: finds the headset and claims its bridge interface.
use super::{link::Link, refuse, Error, Res, Transport};
use crate::usb::{Mode, IDS};
use rsa::RsaPrivateKey;
use rusb::{Device, DeviceHandle, Direction, GlobalContext, TransferType};
use std::{io, time::Duration};

const ID: (u16, u16) = (0x2c55, 0xa100);

pub struct Usb {
    handle: DeviceHandle<GlobalContext>,
    input: u8,
    output: u8,
}

fn io_error(e: rusb::Error) -> io::Error {
    let kind = match e {
        rusb::Error::Timeout => io::ErrorKind::TimedOut,
        rusb::Error::Access => io::ErrorKind::PermissionDenied,
        // What a pulled cable looks like depends on the moment it happens.
        rusb::Error::NoDevice | rusb::Error::Io => return io::Error::new(io::ErrorKind::NotConnected, format!("connection lost ({e})")),
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, e.to_string())
}

impl Transport for Usb {
    fn read(&mut self, max: usize, ms: u64) -> io::Result<Vec<u8>> {
        let mut buf = vec![0; max];
        let n = self.handle.read_bulk(self.input, &mut buf, Duration::from_millis(ms)).map_err(io_error)?;
        buf.truncate(n);
        Ok(buf)
    }

    fn write(&mut self, data: &[u8], ms: u64) -> io::Result<usize> {
        self.handle.write_bulk(self.output, data, Duration::from_millis(ms)).map_err(io_error)
    }
}

/// Headsets in bridge mode. Does not open any.
pub fn devices() -> Res<Vec<Device<GlobalContext>>> {
    let all = rusb::devices().map_err(io_error)?;
    Ok(all.iter().filter(|d| d.device_descriptor().is_ok_and(|x| (x.vendor_id(), x.product_id()) == ID)).collect())
}

/// The interface of guardiand, the program that asks the owner whether to trust a new computer.
const GUARDIAN: u8 = 0x45;

/// Which of the interfaces, by their subclasses, to talk to. Until the first computer signs on after
/// a start there is only guardiand. Then the bridge proper comes before it, and that one cannot take
/// a new key: "Received message with unexpected arg0=3" (seen on our headset, 2026-12-26).
pub fn pick(subclasses: &[u8], ask: bool) -> usize {
    subclasses.iter().position(|s| ask && *s == GUARDIAN).unwrap_or(0)
}

fn claim(device: &Device<GlobalContext>, ask: bool) -> Res<Usb> {
    let handle = device.open().map_err(io_error)?;
    let config = match device.active_config_descriptor() {
        Ok(c) => c,
        Err(_) => {
            handle.set_active_configuration(1).map_err(io_error)?;
            device.active_config_descriptor().map_err(io_error)?
        }
    };
    let all: Vec<_> = config.interfaces().filter_map(|i| i.descriptors().next()).collect();
    let kinds: Vec<u8> = all.iter().map(|d| d.sub_class_code()).collect();
    let Some(first) = all.get(pick(&kinds, ask)) else {
        return refuse("the headset shows no USB interface");
    };
    let find = |d: Direction| {
        first.endpoint_descriptors().find(|e| e.transfer_type() == TransferType::Bulk && e.direction() == d).map(|e| e.address())
    };
    let (Some(input), Some(output)) = (find(Direction::In), find(Direction::Out)) else {
        return refuse("the bridge's USB endpoints are missing");
    };
    handle.claim_interface(first.interface_number()).map_err(io_error)?;
    Ok(Usb { handle, input, output })
}

/// One sign-on without a second try.
/// `ask`: offers an unknown key to the headset and waits so many milliseconds for its trust.
pub fn once(key: &RsaPrivateKey, ask: Option<u64>) -> Res<Link<Usb>> {
    sign_on(key, ask).map_err(|e| match (e, crate::driver::missing()) {
        (Error::Io(_), Some(why)) => io::Error::new(io::ErrorKind::NotConnected, why).into(),
        (e, _) => e,
    })
}

/// Headsets on the cable that do not run Lumin. Only looks at the list, and opens nothing.
fn other_modes() -> Vec<Mode> {
    let Ok(all) = rusb::devices() else { return vec![] };
    let mode = |d: Device<GlobalContext>| {
        let x = d.device_descriptor().ok()?;
        IDS.iter().find(|i| (i.0, i.1) == (x.vendor_id(), x.product_id())).map(|i| i.2)
    };
    all.iter().filter_map(mode).filter(|m| *m != Mode::Lumin).collect()
}

/// `unfinished`: a change of some headset may be half done. In recovery mode there is no number to
/// tell which one, so then nobody is told to start this one.
pub fn absent(others: &[Mode], unfinished: bool) -> String {
    let what = match others {
        [] => return "no headset found; is it awake and the cable in?".into(),
        [Mode::Fastboot, ..] => "the headset is in fastboot mode, so it is not running",
        _ => "the headset is in recovery mode with a dark display, so it is not running",
    };
    let then = match others {
        _ if unfinished => crate::engine::DO_NOT_START,
        [Mode::Fastboot, ..] => "To start it, hold Power for 15 seconds, then press Power once briefly, and wait for the home menu",
        _ => "Check it first, with \"Check the headset\" under Help and recovery or with \"phydre status\": that says whether it may be started",
    };
    format!("{what}. {then}")
}

fn sign_on(key: &RsaPrivateKey, ask: Option<u64>) -> Res<Link<Usb>> {
    let found = devices()?;
    let device = match &found[..] {
        [one] => one,
        [] => return Err(io::Error::new(io::ErrorKind::NotFound, absent(&other_modes(), crate::files::unfinished(&crate::files::records()).is_some())).into()),
        _ => return refuse(super::ONLY_ONE),
    };
    let mut link = Link::new(claim(device, ask.is_some())?);
    link.patience = ask.unwrap_or(link.patience);
    link.connect(key, ask.is_some())?;
    Ok(link)
}

/// Signs on. Up to three tries, because the headset leaves the bus for a moment
/// when it switches the bridge on. Nothing after the sign-on is ever repeated.
pub fn connect(key: &RsaPrivateKey) -> Res<Link<Usb>> {
    let mut last = None;
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }
        match once(key, None) {
            Err(Error::Io(e)) => last = Some(e),
            other => return other,
        }
    }
    Err(last.unwrap().into())
}
