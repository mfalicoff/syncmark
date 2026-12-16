//! BLE: TrouBLE host on Nordic's SoftDevice Controller.
//!
//! One custom service with two characteristics (UUIDs in firmware/README.md):
//!
//! - `frames` (notify): Status then Events frames of `syncmark_core::protocol`, one per
//!   notification;
//! - `control` (write with response): one `protocol::Control` message (Ack / SyncFailed).
//!
//! The radio is off except while a sync runs: a Sync press advertises for [`ADVERTISE_FOR`];
//! the first phone to connect and subscribe gets the frames; its Ack ends the connection.

use embassy_futures::join::join;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use nrf_sdc::SoftdeviceController;
use static_cell::StaticCell;
use syncmark_core::protocol::{self, Control, MAX_FRAME};
use syncmark_display::Link;
use trouble_host::prelude::*;

use crate::app::{AppEvent, EVENTS, SESSION, SYNC_REQUEST, SharedBookmark};

/// How long a Sync press advertises before giving up.
pub const ADVERTISE_FOR: Duration = Duration::from_secs(60);
/// After connecting, how long the phone has to subscribe to `frames`.
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(20);
/// After the last frame, how long the phone has to answer on `control`.
const ACK_TIMEOUT: Duration = Duration::from_secs(30);
/// How long to wait for the phone's MTU exchange once it subscribed.
const MTU_GRACE: Duration = Duration::from_secs(1);
/// ATT MTU the frames are sized for (244-byte notifications).
const WANTED_ATT_MTU: u16 = 247;

pub const DEVICE_NAME: &str = "SyncMark";
/// The service UUID as advertised (little-endian bytes of 5b1d0001-6a1f-4c3e-9c2b-53796e634d6b).
const SERVICE_UUID_LE: [u8; 16] = [0x6b, 0x4d, 0x63, 0x6e, 0x79, 0x53, 0x2b, 0x9c, 0x3e, 0x4c, 0x1f, 0x6a, 0x01, 0x00, 0x1d, 0x5b];

const CONNECTIONS_MAX: usize = 1;
/// Signalling + ATT.
const L2CAP_CHANNELS_MAX: usize = 2;

#[gatt_server]
pub struct Server {
    pub syncmark: SyncMarkService,
}

#[gatt_service(uuid = "5b1d0001-6a1f-4c3e-9c2b-53796e634d6b")]
pub struct SyncMarkService {
    /// Status and Events frames, one per notification.
    #[characteristic(uuid = "5b1d0002-6a1f-4c3e-9c2b-53796e634d6b", notify)]
    pub frames: heapless::Vec<u8, MAX_FRAME>,
    /// One Control message from the phone.
    #[characteristic(uuid = "5b1d0003-6a1f-4c3e-9c2b-53796e634d6b", write)]
    pub control: heapless::Vec<u8, { protocol::MAX_CONTROL }>,
}

type Resources = HostResources<DefaultPacketPool, CONNECTIONS_MAX, L2CAP_CHANNELS_MAX>;

#[embassy_executor::task]
pub async fn task(controller: SoftdeviceController<'static>, address: [u8; 6], bookmark: &'static SharedBookmark) {
    static RESOURCES: StaticCell<Resources> = StaticCell::new();
    let resources = RESOURCES.init(HostResources::new());
    let stack = trouble_host::new(controller, resources).set_random_address(Address::random(address)).build();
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
            SYNC_REQUEST.wait().await;
            report(Link::Searching).await;
            let control = match with_timeout(ADVERTISE_FOR, advertise(&mut peripheral, &server)).await {
                Err(_) => {
                    info!("ble: no phone within {} s", ADVERTISE_FOR.as_secs());
                    Control::SyncFailed
                }
                Ok(Err(_)) => {
                    warn!("ble: advertising failed");
                    Control::SyncFailed
                }
                Ok(Ok(conn)) => {
                    report(Link::Connected).await;
                    let result = session(&stack, &server, &conn, bookmark).await;
                    conn.raw().disconnect();
                    result.unwrap_or_else(|reason| {
                        warn!("ble: sync failed ({})", reason);
                        Control::SyncFailed
                    })
                }
            };
            EVENTS.send(AppEvent::Control(control)).await;
            report(Link::Off).await;
        }
    };
    join(host, syncs).await;
}

async fn report(link: Link) {
    EVENTS.send(AppEvent::Link(link)).await;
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

/// One sync over an open connection. Returns the phone's Control answer.
async fn session(
    stack: &Stack<'_, SoftdeviceController<'static>, DefaultPacketPool>,
    server: &Server<'_>,
    conn: &GattConnection<'_, '_, DefaultPacketPool>,
    bookmark: &'static SharedBookmark,
) -> Result<Control, &'static str> {
    // Bigger link-layer packets (data length extension) and the 2M PHY; the phone may refuse.
    if conn.raw().update_data_length(stack, 251, 2120).await.is_err() {
        warn!("ble: data length extension refused");
    }
    if conn.raw().set_phy(stack, PhyKind::Le2M).await.is_err() {
        warn!("ble: 2M PHY refused");
    }

    let subscribed: Signal<NoopRawMutex, ()> = Signal::new();
    let answer: Signal<NoopRawMutex, Control> = Signal::new();

    let events = async {
        loop {
            match conn.next().await {
                GattConnectionEvent::Disconnected { .. } => return,
                GattConnectionEvent::Gatt { event } => {
                    let control = match &event {
                        GattEvent::Write(write) if write.handle() == server.syncmark.control.handle => {
                            Some(write.with_data(|_, data| Control::decode(data)))
                        }
                        _ => None,
                    };
                    let reply = match control {
                        Some(Ok(control)) => {
                            answer.signal(control);
                            event.accept()
                        }
                        Some(Err(_)) => event.reject(AttErrorCode::VALUE_NOT_ALLOWED),
                        None => event.accept(),
                    };
                    if let Ok(reply) = reply {
                        reply.send().await;
                    }
                    if server.syncmark.frames.should_notify(conn) {
                        subscribed.signal(());
                    }
                }
                _ => {}
            }
        }
    };

    let flow = async {
        with_timeout(SUBSCRIBE_TIMEOUT, subscribed.wait()).await.map_err(|_| "not subscribed")?;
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
        let mut buf = [0u8; MAX_FRAME];
        let frames = sync.frame_count(per_frame);
        for index in 0..frames {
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

    match select(events, flow).await {
        Either::First(()) => Err("disconnected"),
        Either::Second(result) => result,
    }
}
