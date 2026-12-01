//! The seat's reports between two observations (RFC 0002 section 7,
//! "Delivery"): executed actions, refusals at execution, events and alerts,
//! numbered from 0 in the order the frames produced them.
//!
//! Each observation of the seat takes what has come since its previous one,
//! with the range of numbers it covers. A seat that does not observe for
//! long keeps at most [`MAX_KEPT`] reports; the oldest are dropped first and
//! the next range says so (`history_lost`).

use std::collections::VecDeque;

use crate::proto;

/// Reports kept between two observations of the seat.
pub(crate) const MAX_KEPT: usize = 65_536;

/// One frame's reports, in the order they are numbered.
#[derive(Default)]
pub(crate) struct FrameReports {
    pub actions: Vec<proto::ExecutedAction>,
    pub errors: Vec<proto::ActionError>,
    pub events: Vec<proto::Event>,
    pub alerts: Vec<proto::Alert>,
}

/// What one observation carries.
#[derive(Default)]
pub(crate) struct Delivery {
    pub actions: Vec<proto::ExecutedAction>,
    pub errors: Vec<proto::ActionError>,
    pub events: Vec<proto::Event>,
    pub alerts: Vec<proto::Alert>,
    pub range: proto::ReportRange,
}

#[derive(Default, Clone)]
pub(crate) struct Reports {
    /// The number the next report takes.
    next: u64,
    /// The first number the next delivery covers.
    begin: u64,
    lost: bool,
    actions: VecDeque<proto::ExecutedAction>,
    errors: VecDeque<proto::ActionError>,
    events: VecDeque<proto::Event>,
    alerts: VecDeque<proto::Alert>,
}

impl Reports {
    /// Number and keep one frame's reports: its executed actions, then its
    /// refusals, events and alerts.
    pub(crate) fn keep(&mut self, frame: FrameReports) {
        for mut action in frame.actions {
            action.sequence = self.number();
            self.actions.push_back(action);
        }
        for mut error in frame.errors {
            error.sequence = self.number();
            self.errors.push_back(error);
        }
        for mut event in frame.events {
            event.sequence = self.number();
            self.events.push_back(event);
        }
        for mut alert in frame.alerts {
            alert.sequence = self.number();
            self.alerts.push_back(alert);
        }
        while self.len() > MAX_KEPT {
            self.drop_oldest();
        }
    }

    /// Everything since the previous delivery, with its range.
    pub(crate) fn deliver(&mut self) -> Delivery {
        let delivery = Delivery {
            actions: self.actions.drain(..).collect(),
            errors: self.errors.drain(..).collect(),
            events: self.events.drain(..).collect(),
            alerts: self.alerts.drain(..).collect(),
            range: proto::ReportRange {
                begin: self.begin,
                end: self.next,
                history_lost: self.lost,
            },
        };
        self.begin = self.next;
        self.lost = false;
        delivery
    }

    fn number(&mut self) -> u64 {
        let number = self.next;
        self.next += 1;
        number
    }

    fn len(&self) -> usize {
        self.actions.len() + self.errors.len() + self.events.len() + self.alerts.len()
    }

    /// Drop the lowest-numbered report kept; the next delivery starts after it.
    fn drop_oldest(&mut self) {
        let fronts = [
            self.actions.front().map(|report| report.sequence),
            self.errors.front().map(|report| report.sequence),
            self.events.front().map(|report| report.sequence),
            self.alerts.front().map(|report| report.sequence),
        ];
        let Some((list, sequence)) = fronts
            .iter()
            .enumerate()
            .filter_map(|(list, sequence)| sequence.map(|sequence| (list, sequence)))
            .min_by_key(|&(_, sequence)| sequence)
        else {
            return;
        };
        match list {
            0 => drop(self.actions.pop_front()),
            1 => drop(self.errors.pop_front()),
            2 => drop(self.events.pop_front()),
            _ => drop(self.alerts.pop_front()),
        }
        self.begin = sequence + 1;
        self.lost = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{FrameReports, MAX_KEPT, Reports};
    use crate::proto;

    fn event() -> proto::Event {
        proto::Event::default()
    }

    #[test]
    fn a_seat_that_stops_observing_keeps_the_newest_reports_and_is_told_some_were_lost() {
        let mut reports = Reports::default();
        reports.keep(FrameReports {
            events: vec![event(); MAX_KEPT + 3],
            ..FrameReports::default()
        });
        let delivery = reports.deliver();
        assert_eq!(delivery.events.len(), MAX_KEPT);
        assert_eq!(delivery.events[0].sequence, 3);
        assert_eq!(
            delivery.range,
            proto::ReportRange {
                begin: 3,
                end: MAX_KEPT as u64 + 3,
                history_lost: true,
            }
        );
        // The next delivery starts where this one ended, with nothing lost.
        reports.keep(FrameReports {
            alerts: vec![proto::Alert::default()],
            ..FrameReports::default()
        });
        let next = reports.deliver();
        assert_eq!(next.alerts[0].sequence, MAX_KEPT as u64 + 3);
        assert!(!next.range.history_lost);
        assert_eq!(next.range.begin, MAX_KEPT as u64 + 3);
    }
}
