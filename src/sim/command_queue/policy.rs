//! The cadence a local OutList transfers at, shared by the network path and
//! the in-process lockstep seats (`sim::seat_exchange`).
//!
//! `net::command_exchange` applies this to SendOutList649CA0's stamping of the
//! local commands; it lives beside the OutList so the simulation can stamp
//! in-process seats without depending on `net`.

use std::num::NonZeroU32;

/// Transfer cadence and the execution frame assigned to local commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkSendPolicy {
    /// VERA solo online play: no other human needs a synchronization window.
    /// Keep the shared command dispatcher, with only frame0's priming delay.
    Local,
    /// Send every frame and stamp `current_frame + max_ahead`.
    EveryFrame,
    /// Mode 2 sends only on `frame_send_rate` boundaries and rounds the
    /// execute frame up to a boundary as well.
    FrameSendRate2 { frame_send_rate: NonZeroU32 },
}

impl NetworkSendPolicy {
    /// Whether the network path transfers its local queue on this frame.
    pub fn should_send(self, current_frame: u32) -> bool {
        match self {
            Self::Local | Self::EveryFrame => true,
            Self::FrameSendRate2 { frame_send_rate } => {
                let rate = frame_send_rate.get();
                let boundary = current_frame
                    .wrapping_add(rate.wrapping_sub(1))
                    .wrapping_div(rate)
                    .wrapping_mul(rate);
                current_frame == boundary
            }
        }
    }

    /// Frame written into each record at network transfer time.
    pub fn execute_frame(self, current_frame: u32, max_ahead: u32) -> u32 {
        match self {
            Self::Local => current_frame.max(1),
            Self::EveryFrame => current_frame.wrapping_add(max_ahead),
            Self::FrameSendRate2 { frame_send_rate } => {
                let rate = frame_send_rate.get();
                rate.wrapping_add(current_frame)
                    .wrapping_sub(1)
                    .wrapping_add(max_ahead)
                    .wrapping_div(rate)
                    .wrapping_mul(rate)
            }
        }
    }

    /// FRAMEINFO reports the source frame as execute-frame minus delay.
    /// Native policies retain MaxAhead's low byte, independent of rounding.
    pub fn delay(self, current_frame: u32, max_ahead: u32) -> u8 {
        match self {
            Self::Local => self
                .execute_frame(current_frame, max_ahead)
                .wrapping_sub(current_frame) as u8,
            Self::EveryFrame | Self::FrameSendRate2 { .. } => max_ahead as u8,
        }
    }
}
