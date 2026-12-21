//! BLE: TrouBLE host on the chip's controller (`crate::BleController`): Nordic's SoftDevice
//! Controller in this crate, the ESP32-C3's controller through esp-radio in `firmware-esp`,
//! which compiles this same file (nothing here is chip-specific).
//!
//! One custom service with two characteristics (UUIDs in firmware/README.md):
//!
//! - `frames` (notify): Status then Events frames of `syncmark_core::protocol`, one per
//!   notification;
//! - `control` (write with response): one `protocol::Control` message (Ack / SyncFailed), and
//!   before it, per slot, a `protocol::Title` (the book name the bookmark shows) and a
//!   `protocol::RemotePage` (where the ebook is: "ebook ahead" / "in sync").
//!
//! Both require an authenticated (passkey-paired) encrypted link at the ATT level, and on top
//! of that `syncmark_core::pairing::LinkGuard` only lets the *bonded* phone sync: frames are
//! sent and Control writes accepted only once the link is encrypted with the stored bond.
//!
//! The radio is off except while a sync or a pairing runs:
//!
//! - a Sync press advertises for [`ADVERTISE_FOR`]; the bonded phone connects, re-encrypts with
//!   its bond, subscribes and gets the frames; its Ack ends the connection;
//! - the pairing gesture forgets the bond and advertises for [`ADVERTISE_FOR`]; the first phone
//!   to complete LE Secure Connections passkey entry (the passkey is on the e-paper) with
//!   bonding becomes the bonded phone. If it then subscribes, it gets a sync as well.

use core::cell::Cell;

use embassy_futures::join::join;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use static_cell::StaticCell;
use syncmark_core::pairing::{LinkEvent, LinkGuard, Mode, Verdict};
use syncmark_core::persist::BondRecord;
use syncmark_core::protocol::{self, Control, MAX_FRAME, RemotePage, Title};
use syncmark_display::{Link, Pairing};
use trouble_host::prelude::*;
use trouble_host::{BondInformation, Identity, IdentityResolvingKey, LongTermKey};

use crate::BleController;
use crate::app::{AppEvent, EVENTS, PAIR_REQUEST, SESSION, SYNC_REQUEST, SharedBookmark};

/// How long a Sync press or the pairing gesture advertises before giving up.
pub const ADVERTISE_FOR: Duration = Duration::from_secs(60);
/// After connecting, how long the phone has to subscribe to `frames` (sync mode).
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(20);
/// After the phone's answer, how long to keep the link up so its Write Response goes out.
const ANSWER_GRACE: Duration = Duration::from_millis(300);
/// In pairing mode the reader also has to type the passkey.
const PAIRING_TIMEOUT: Duration = Duration::from_secs(60);
/// After the last frame, how long the phone has to answer on `control`.
const ACK_TIMEOUT: Duration = Duration::from_secs(30);
/// How long to wait for the phone's MTU exchange once it subscribed.
const MTU_GRACE: Duration = Duration::from_secs(1);
/// ATT MTU the frames are sized for (244-byte notifications).
const WANTED_ATT_MTU: u16 = 247;
/// How long "PAIRED" / "PAIRING FAILED" / "NOT PAIRED" stay on screen.
const PAIRING_RESULT_FOR: Duration = Duration::from_secs(5);

pub const DEVICE_NAME: &str = "SyncMark";
/// The service UUID as advertised (little-endian bytes of 5b1d0001-6a1f-4c3e-9c2b-53796e634d6b).
const SERVICE_UUID_LE: [u8; 16] = [0x6b, 0x4d, 0x63, 0x6e, 0x79, 0x53, 0x2b, 0x9c, 0x3e, 0x4c, 0x1f, 0x6a, 0x01, 0x00, 0x1d, 0x5b];

const CONNECTIONS_MAX: usize = 1;
/// Signalling + ATT.
const L2CAP_CHANNELS_MAX: usize = 2;
const ADV_SETS: usize = 1;
/// One user, one phone.
const BONDS_MAX: usize = 1;

#[gatt_server]
pub struct Server {
    pub syncmark: SyncMarkService,
}

#[gatt_service(uuid = "5b1d0001-6a1f-4c3e-9c2b-53796e634d6b")]
pub struct SyncMarkService {
    /// Status and Events frames, one per notification. Subscribing needs an authenticated link.
    #[characteristic(uuid = "5b1d0002-6a1f-4c3e-9c2b-53796e634d6b", notify, permissions(authenticated))]
    pub frames: heapless::Vec<u8, MAX_FRAME>,
    /// One Control message from the phone. Writing needs an authenticated link.
    #[characteristic(uuid = "5b1d0003-6a1f-4c3e-9c2b-53796e634d6b", write, permissions(authenticated))]
    pub control: heapless::Vec<u8, { protocol::MAX_CONTROL }>,
}

type Resources = HostResources<DefaultPacketPool, CONNECTIONS_MAX, L2CAP_CHANNELS_MAX, ADV_SETS, BONDS_MAX>;
type BleStack = Stack<'static, BleController, DefaultPacketPool>;

/// `address`: the static random address (the same on every boot, so the bonded phone finds the
/// bookmark again). `bond`: the paired phone from flash.
#[embassy_executor::task]
pub async fn task(
    controller: BleController,
    address: [u8; 6],
    bookmark: &'static SharedBookmark,
    bond: Option<BondRecord>,
) {
    static RESOURCES: StaticCell<Resources> = StaticCell::new();
    static STACK: StaticCell<BleStack> = StaticCell::new();
    let resources = RESOURCES.init(HostResources::new());
    let stack: &'static BleStack = STACK.init(
        trouble_host::new(controller, resources)
            .set_random_address(Address::random(address))
            // A display and no keyboard: the bookmark shows the passkey, the phone types it.
            .set_io_capabilities(IoCapabilities::DisplayOnly)
            .build(),
    );
    if let Some(bond) = bond {
        match stack.add_bond_information(bond_information(&bond)) {
            Ok(()) => info!("ble: bonded phone restored"),
            Err(_) => warn!("ble: could not restore the bond"),
        }
    }
    let mut runner = stack.runner();
    let mut peripheral = stack.peripheral();
    let server = match Server::new_with_config(GapConfig::default(DEVICE_NAME)) {
        Ok(server) => server,
        Err(_) => panic!("GATT table does not fit"),
    };
    info!("ble: ready");

    let host = async {
        loop {
            if runner.run().await.is_err() {
                warn!("ble: host stopped, restarting");
            }
        }
    };
    let syncs = async {
        loop {
            let mode = match select(SYNC_REQUEST.wait(), PAIR_REQUEST.wait()).await {
                Either::First(()) => Mode::Sync,
                Either::Second(()) => Mode::Pairing,
            };
            match mode {
                Mode::Sync if !has_bond(stack) => {
                    info!("ble: no paired phone; hold Up + Down for 5 s to pair");
                    show_pairing_result(Pairing::NotPaired).await;
                    continue;
                }
                Mode::Sync => {}
                Mode::Pairing => {
                    forget_bonds(stack);
                    pairing(Some(Pairing::Waiting)).await;
                }
            }

            report(Link::Searching).await;
            let outcome = match with_timeout(ADVERTISE_FOR, advertise(&mut peripheral, &server)).await {
                Err(_) => {
                    info!("ble: no phone within {} s", ADVERTISE_FOR.as_secs());
                    Outcome::failed()
                }
                Ok(Err(_)) => {
                    warn!("ble: advertising failed");
                    Outcome::failed()
                }
                Ok(Ok(conn)) => {
                    report(Link::Connected).await;
                    let outcome = session(stack, &server, &conn, bookmark, mode).await;
                    if outcome.control.is_some() {
                        // Let the controller send the Write Response to the phone's answer
                        // before the link goes down.
                        Timer::after(ANSWER_GRACE).await;
                    }
                    conn.raw().disconnect();
                    outcome
                }
            };

            if let Some(reason) = outcome.error {
                warn!("ble: {} ended: {}", mode_name(mode), reason);
            }
            // Sync mode always answers the bookmark (an Ack, or SyncFailed to keep the events);
            // pairing mode only if a sync actually started.
            if mode == Mode::Sync || outcome.sync_started {
                EVENTS.send(AppEvent::Control(outcome.control.unwrap_or(Control::SyncFailed))).await;
            }
            report(Link::Off).await;
            if mode == Mode::Pairing {
                show_pairing_result(if outcome.paired { Pairing::Paired } else { Pairing::Failed }).await;
            }
        }
    };
    join(host, syncs).await;
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Sync => "sync",
        Mode::Pairing => "pairing",
    }
}

async fn report(link: Link) {
    EVENTS.send(AppEvent::Link(link)).await;
}

async fn pairing(screen: Option<Pairing>) {
    EVENTS.send(AppEvent::Pairing(screen)).await;
}

/// Show a pairing result for a few seconds, then the page again. A new Sync press or pairing
/// gesture cuts it short.
async fn show_pairing_result(result: Pairing) {
    pairing(Some(result)).await;
    Timer::after(PAIRING_RESULT_FOR).await;
    pairing(None).await;
}

fn has_bond(stack: &BleStack) -> bool {
    stack.with_bond_information(|bonds| !bonds.is_empty())
}

fn forget_bonds(stack: &BleStack) {
    let mut identities: heapless::Vec<Identity, BONDS_MAX> = heapless::Vec::new();
    stack.with_bond_information(|bonds| {
        for bond in bonds {
            let _ = identities.push(bond.identity);
        }
    });
    for identity in identities {
        if stack.remove_bond_information(identity).is_err() {
            warn!("ble: could not remove a bond");
        }
    }
}

/// Flash record to TrouBLE bond.
fn bond_information(bond: &BondRecord) -> BondInformation {
    let identity = Identity {
        addr: Address::new(AddrKind(bond.peer_addr_kind), BdAddr::new(bond.peer_addr)),
        irk: bond.peer_irk.and_then(IdentityResolvingKey::new),
    };
    let level = if bond.authenticated { SecurityLevel::EncryptedAuthenticated } else { SecurityLevel::Encrypted };
    BondInformation::new(identity, LongTermKey::new(bond.ltk), level, true)
}

/// TrouBLE bond to flash record.
fn bond_record(bond: &BondInformation) -> BondRecord {
    let mut peer_addr = [0u8; 6];
    peer_addr.copy_from_slice(bond.identity.addr.addr.raw());
    BondRecord {
        peer_addr_kind: bond.identity.addr.kind.into_inner(),
        peer_addr,
        peer_irk: bond.identity.irk.map(|irk| u128::from(&irk)),
        ltk: u128::from(&bond.ltk),
        authenticated: bond.security_level.authenticated(),
    }
}

async fn advertise<'v, 's, C: Controller>(
    peripheral: &mut Peripheral<'v, C, DefaultPacketPool>,
    server: &'s Server<'v>,
) -> Result<GattConnection<'v, 's, DefaultPacketPool>, BleHostError<C::Error>> {
    let mut adv_data = [0u8; 31];
    // 3 + 18 + 10 = 31 bytes: flags, the service UUID (phones filter on it) and the name.
    let len = AdStructure::encode_slice(
        &[
            AdStructure::Flags(LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED),
            AdStructure::CompleteServiceUuids128(&[SERVICE_UUID_LE]),
            AdStructure::CompleteLocalName(DEVICE_NAME.as_bytes()),
        ],
        &mut adv_data[..],
    )?;
    let params = AdvertisementParameters {
        // Fast advertising: the reader is waiting with the app open.
        interval_min: Duration::from_millis(20),
        interval_max: Duration::from_millis(30),
        ..Default::default()
    };
    let advertiser =
        peripheral.advertise(&params, Advertisement::ConnectableScannableUndirected { adv_data: &adv_data[..len], scan_data: &[] }).await?;
    info!("ble: advertising");
    let conn = advertiser.accept().await?.with_attribute_server(server)?;
    info!("ble: connected");
    Ok(conn)
}

/// How one connection ended.
struct Outcome {
    /// The phone's answer, if the sync got that far.
    control: Option<Control>,
    /// `Bookmark::start_sync` ran, so the bookmark expects a Control answer.
    sync_started: bool,
    /// Pairing mode: a new bond was stored.
    paired: bool,
    error: Option<&'static str>,
}

impl Outcome {
    fn failed() -> Self {
        Self { control: None, sync_started: false, paired: false, error: None }
    }
}

/// A message the phone wrote to `control`.
enum Written {
    Control(Control),
    Title(Title),
    RemotePage(RemotePage),
}

/// One connection: security, then (once authorized and subscribed) a sync.
async fn session(
    stack: &BleStack,
    server: &Server<'_>,
    conn: &GattConnection<'_, '_, DefaultPacketPool>,
    bookmark: &'static SharedBookmark,
    mode: Mode,
) -> Outcome {
    // Bigger link-layer packets (data length extension) and the 2M PHY; the phone may refuse.
    if conn.raw().update_data_length(stack, 251, 2120).await.is_err() {
        warn!("ble: data length extension refused");
    }
    if conn.raw().set_phy(stack, PhyKind::Le2M).await.is_err() {
        warn!("ble: 2M PHY refused");
    }
    // Only pairing mode may create a bond.
    if conn.raw().set_bondable(mode == Mode::Pairing).is_err() {
        warn!("ble: set_bondable failed");
    }
    // Pairing mode: a Security Request makes the phone pair straight away rather than on its
    // first ATT error. Sync mode sends none: the bonded phone encrypts with its bond on its own
    // (the characteristics need an authenticated link). A Security Request there starts
    // TrouBLE's pairing state machine, which reports the phone's bonded re-encryption as
    // `PairingComplete` (no `Encrypted` with the stored bond), and the guard rejected every
    // sync as "pairing outside pairing mode" (seen on an X4 with an iPhone).
    if mode == Mode::Pairing && conn.raw().request_security().is_err() {
        warn!("ble: security request failed");
    }

    let guard = Cell::new(LinkGuard::new(mode));
    let paired = Cell::new(false);
    let sync_started = Cell::new(false);
    let subscribed: Signal<NoopRawMutex, ()> = Signal::new();
    // The phone wrote the `frames` CCCD on this connection. TrouBLE keeps a bonded phone's CCCD
    // across connections, so `should_notify` is already true when it reconnects, before the app
    // has discovered the service and listens; frames sent then are lost (every sync after the
    // first failed). Wait for the app's own subscribe write instead.
    let subscribe_written = Cell::new(false);
    let answer: Signal<NoopRawMutex, Control> = Signal::new();

    // Runs until the phone disconnects or the guard rejects the link; returns why.
    let events = async {
        loop {
            let link_event = match conn.next().await {
                GattConnectionEvent::Disconnected { .. } => return "disconnected",
                GattConnectionEvent::PassKeyDisplay(key) => Some(LinkEvent::PasskeyDisplay(key.value())),
                GattConnectionEvent::PairingComplete { security_level, bond } => {
                    let bonded = bond.as_ref().is_some_and(|b| b.is_bonded);
                    let verdict =
                        on_link_event(&guard, LinkEvent::PairingComplete { authenticated: security_level.authenticated(), bonded });
                    match (verdict, bond) {
                        (Verdict::StoreBond, Some(bond)) => {
                            info!("ble: paired");
                            paired.set(true);
                            pairing(None).await;
                            EVENTS.send(AppEvent::Bonded(bond_record(&bond))).await;
                        }
                        (Verdict::Reject(reason), _) => return reason,
                        _ => {}
                    }
                    None
                }
                GattConnectionEvent::PairingFailed(_) => Some(LinkEvent::PairingFailed),
                GattConnectionEvent::Encrypted { security_level, bond } => {
                    Some(LinkEvent::Encrypted { authenticated: security_level.authenticated(), with_stored_bond: bond.is_some() })
                }
                GattConnectionEvent::BondLost => Some(LinkEvent::BondLost),
                GattConnectionEvent::Gatt { event } => {
                    if let GattEvent::Write(write) = &event
                        && Some(write.handle()) == server.syncmark.frames.cccd_handle
                    {
                        subscribe_written.set(true);
                    }
                    let control = match &event {
                        GattEvent::Write(write) if write.handle() == server.syncmark.control.handle => {
                            Some(write.with_data(|_, data| match (Title::decode(data), RemotePage::decode(data)) {
                                (Ok(title), _) => Ok(Written::Title(title)),
                                (_, Ok(remote)) => Ok(Written::RemotePage(remote)),
                                _ => Control::decode(data).map(Written::Control),
                            }))
                        }
                        _ => None,
                    };
                    let authorized = guard.get().authorized();
                    // Signalled only after the Write Response is queued: the answer ends the
                    // sync, `select` then drops this loop and the link is closed, and a response
                    // still pending was lost (iOS reported the Ack write as failed although the
                    // bookmark had taken it).
                    let mut answered = None;
                    let mut titled = None;
                    let mut remote_page = None;
                    let reply = match control {
                        // The ATT permission already demands an authenticated link; only the
                        // bonded phone (or the one just paired) may answer a sync or name books.
                        Some(_) if !authorized => event.reject(AttErrorCode::INSUFFICIENT_AUTHENTICATION),
                        Some(Ok(Written::Title(title))) => {
                            titled = Some(title);
                            event.accept()
                        }
                        Some(Ok(Written::RemotePage(remote))) => {
                            remote_page = Some(remote);
                            event.accept()
                        }
                        Some(Ok(Written::Control(control))) => {
                            // Only an answer to a sync that started counts (the app's pairing step
                            // writes SyncFailed just to trigger pairing on iOS).
                            if sync_started.get() {
                                answered = Some(control);
                            }
                            event.accept()
                        }
                        Some(Err(_)) => event.reject(AttErrorCode::VALUE_NOT_ALLOWED),
                        None => event.accept(),
                    };
                    if let Ok(reply) = reply {
                        reply.send().await;
                    }
                    if let Some(title) = titled {
                        EVENTS.send(AppEvent::Title(title)).await;
                    }
                    if let Some(remote) = remote_page {
                        EVENTS.send(AppEvent::RemotePage(remote)).await;
                    }
                    if let Some(control) = answered {
                        answer.signal(control);
                    }
                    None
                }
                _ => None,
            };
            if let Some(link_event) = link_event {
                match on_link_event(&guard, link_event) {
                    Verdict::Reject(reason) => return reason,
                    Verdict::ShowPasskey(key) => {
                        info!("ble: passkey on screen");
                        pairing(Some(Pairing::Passkey(key))).await;
                    }
                    Verdict::Authorized => info!("ble: bonded phone, link encrypted"),
                    Verdict::StoreBond | Verdict::Wait => {}
                }
            }
            if subscribe_written.get() && guard.get().authorized() && server.syncmark.frames.should_notify(conn) {
                subscribed.signal(());
            }
        }
    };

    let flow = async {
        let wait = if mode == Mode::Pairing { PAIRING_TIMEOUT } else { SUBSCRIBE_TIMEOUT };
        with_timeout(wait, subscribed.wait()).await.map_err(|_| "not subscribed")?;
        // Phones usually exchange the MTU before subscribing; give a late exchange a moment.
        let deadline = Instant::now() + MTU_GRACE;
        while conn.raw().att_mtu() < WANTED_ATT_MTU && Instant::now() < deadline {
            Timer::after_millis(100).await;
        }
        let mtu = conn.raw().att_mtu();
        let per_frame = protocol::events_per_frame(usize::from(mtu) - 3).ok_or("ATT MTU too small for a status frame")?;
        info!("ble: ATT MTU {}, {} events per frame", mtu, per_frame);

        SESSION.reset();
        EVENTS.send(AppEvent::StartSync).await;
        let sync = SESSION.wait().await.ok_or("sync refused")?;
        sync_started.set(true);
        let mut buf = [0u8; MAX_FRAME];
        let frames = sync.frame_count(per_frame);
        for index in 0..frames {
            if !guard.get().authorized() {
                return Err("link no longer authorized");
            }
            let len = {
                let bm = bookmark.lock().await;
                match sync.frame(&bm, index, per_frame, &mut buf) {
                    Some(frame) => frame.len(),
                    None => break,
                }
            };
            server.syncmark.frames.notify_raw(conn, &buf[..len], false).await.map_err(|_| "notify failed")?;
        }
        info!("ble: sent {} frames, waiting for the ack", frames);
        with_timeout(ACK_TIMEOUT, answer.wait()).await.map_err(|_| "no answer")
    };

    let (control, error) = match select(events, flow).await {
        Either::First(reason) => (None, Some(reason)),
        Either::Second(Ok(control)) => (Some(control), None),
        Either::Second(Err(reason)) => (None, Some(reason)),
    };
    // A phone that pairs and then hangs up (the app's Pair button) is a successful pairing.
    let error = if mode == Mode::Pairing && paired.get() && !sync_started.get() { None } else { error };
    Outcome { control, sync_started: sync_started.get(), paired: paired.get(), error }
}

fn on_link_event(guard: &Cell<LinkGuard>, event: LinkEvent) -> Verdict {
    let mut g = guard.get();
    let verdict = g.on(event);
    guard.set(g);
    if let Verdict::Reject(reason) = verdict {
        warn!("ble: link rejected: {}", reason);
    }
    verdict
}
