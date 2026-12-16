//! Who may sync: the security policy of a BLE connection, independent of the BLE stack.
//!
//! The bookmark bonds with one phone (LE Secure Connections, passkey entry: the bookmark shows a
//! 6-digit passkey, the reader types it on the phone, so the link is MITM-protected). After that:
//!
//! - **Sync mode** (a short Sync press): only the bonded phone is served. The link must be
//!   encrypted *with the stored bond* and authenticated before any frame is sent or any Control
//!   write is accepted. Any attempt to pair is refused and disconnected, so a stranger in range
//!   cannot get a fresh key during the sync window.
//! - **Pairing mode** (Up + Down held 5 s): the old bond is already forgotten; the first phone
//!   that completes an *authenticated, bonding* pairing becomes the bonded phone. Just Works
//!   (unauthenticated) or non-bonding pairings are refused.
//!
//! The firmware feeds connection events into a [`LinkGuard`] and acts on the [`Verdict`]s; the
//! GATT permissions (`authenticated` on the `frames` CCCD and `control`) are a second fence.

/// Why the bookmark is advertising.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Serve the bonded phone only.
    Sync,
    /// Accept one new phone, which becomes the bonded phone.
    Pairing,
}

/// Security events of one connection, as reported by the BLE stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    /// Passkey entry started: show this 6-digit passkey.
    PasskeyDisplay(u32),
    /// Pairing finished. `authenticated`: MITM-protected (passkey); `bonded`: both sides bond.
    PairingComplete {
        authenticated: bool,
        bonded: bool,
    },
    PairingFailed,
    /// The link is encrypted. `with_stored_bond`: the key came from a stored bond rather than a
    /// pairing on this connection.
    Encrypted {
        authenticated: bool,
        with_stored_bond: bool,
    },
    /// The phone tried to pair although it is bonded (it lost its keys).
    BondLost,
}

/// What the firmware should do about a [`LinkEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing to do yet.
    Wait,
    /// Show the passkey on the display.
    ShowPasskey(u32),
    /// Pairing succeeded: persist the bond; the link is now authorized.
    StoreBond,
    /// The link is authorized: frames may be sent and Control writes accepted.
    Authorized,
    /// Disconnect; the reason is for the log.
    Reject(&'static str),
}

/// The security state of one connection. See the [module docs](self).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkGuard {
    mode: Mode,
    authorized: bool,
    rejected: bool,
}

impl LinkGuard {
    pub const fn new(mode: Mode) -> Self {
        Self { mode, authorized: false, rejected: false }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// True once the link may carry reading data and acks. Never true after a rejection.
    pub fn authorized(&self) -> bool {
        self.authorized && !self.rejected
    }

    pub fn on(&mut self, event: LinkEvent) -> Verdict {
        if self.rejected {
            return Verdict::Reject("already rejected");
        }
        let verdict = match (self.mode, event) {
            (Mode::Sync, LinkEvent::Encrypted { authenticated: true, with_stored_bond: true }) => Verdict::Authorized,
            (Mode::Sync, LinkEvent::Encrypted { authenticated: false, .. }) => Verdict::Reject("bond is not authenticated"),
            (Mode::Sync, LinkEvent::Encrypted { with_stored_bond: false, .. }) => Verdict::Reject("not the bonded phone"),
            (Mode::Sync, LinkEvent::PasskeyDisplay(_) | LinkEvent::PairingComplete { .. } | LinkEvent::BondLost) => {
                Verdict::Reject("pairing outside pairing mode")
            }
            (_, LinkEvent::PairingFailed) => Verdict::Reject("pairing failed"),

            (Mode::Pairing, LinkEvent::PasskeyDisplay(key)) if !self.authorized => Verdict::ShowPasskey(key % 1_000_000),
            (Mode::Pairing, LinkEvent::PasskeyDisplay(_)) => Verdict::Reject("second pairing on one connection"),
            (Mode::Pairing, LinkEvent::PairingComplete { authenticated: true, bonded: true }) if !self.authorized => Verdict::StoreBond,
            (Mode::Pairing, LinkEvent::PairingComplete { authenticated: false, .. }) => {
                Verdict::Reject("pairing without passkey (Just Works)")
            }
            (Mode::Pairing, LinkEvent::PairingComplete { bonded: false, .. }) => Verdict::Reject("phone did not bond"),
            (Mode::Pairing, LinkEvent::PairingComplete { .. }) => Verdict::Reject("second pairing on one connection"),
            // Fires alongside PairingComplete; the bond decides.
            (Mode::Pairing, LinkEvent::Encrypted { .. } | LinkEvent::BondLost) => Verdict::Wait,
        };
        match verdict {
            Verdict::Authorized | Verdict::StoreBond => self.authorized = true,
            Verdict::Reject(_) => self.rejected = true,
            Verdict::Wait | Verdict::ShowPasskey(_) => {}
        }
        verdict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BONDED: LinkEvent = LinkEvent::Encrypted { authenticated: true, with_stored_bond: true };

    #[test]
    fn sync_mode_serves_only_the_bonded_phone() {
        let mut g = LinkGuard::new(Mode::Sync);
        assert!(!g.authorized(), "nothing before encryption");
        assert_eq!(g.on(BONDED), Verdict::Authorized);
        assert!(g.authorized());
    }

    #[test]
    fn sync_mode_refuses_pairing_and_strangers() {
        for event in [
            LinkEvent::PasskeyDisplay(123_456),
            LinkEvent::PairingComplete { authenticated: true, bonded: true },
            LinkEvent::BondLost,
            LinkEvent::PairingFailed,
            LinkEvent::Encrypted { authenticated: true, with_stored_bond: false },
            LinkEvent::Encrypted { authenticated: false, with_stored_bond: true },
        ] {
            let mut g = LinkGuard::new(Mode::Sync);
            assert!(matches!(g.on(event), Verdict::Reject(_)), "{event:?}");
            assert!(!g.authorized());
            assert!(matches!(g.on(BONDED), Verdict::Reject(_)), "a rejected link stays rejected");
            assert!(!g.authorized());
        }
    }

    #[test]
    fn pairing_mode_bonds_with_a_passkey() {
        let mut g = LinkGuard::new(Mode::Pairing);
        assert_eq!(g.on(LinkEvent::PasskeyDisplay(42)), Verdict::ShowPasskey(42));
        assert!(!g.authorized());
        assert_eq!(g.on(LinkEvent::Encrypted { authenticated: true, with_stored_bond: false }), Verdict::Wait);
        assert!(!g.authorized(), "encryption alone does not authorize");
        assert_eq!(g.on(LinkEvent::PairingComplete { authenticated: true, bonded: true }), Verdict::StoreBond);
        assert!(g.authorized());
        assert!(matches!(g.on(LinkEvent::PasskeyDisplay(1)), Verdict::Reject(_)), "no second pairing");
        assert!(!g.authorized());
    }

    #[test]
    fn pairing_mode_refuses_just_works_and_non_bonding() {
        for event in [
            LinkEvent::PairingComplete { authenticated: false, bonded: true },
            LinkEvent::PairingComplete { authenticated: true, bonded: false },
            LinkEvent::PairingFailed,
        ] {
            let mut g = LinkGuard::new(Mode::Pairing);
            assert!(matches!(g.on(event), Verdict::Reject(_)), "{event:?}");
            assert!(!g.authorized());
        }
    }
}
