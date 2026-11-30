// SPDX-License-Identifier: BSD-3-Clause
//!
//! On-board clock and date programming. The X52 Pro keeps its own clock, so the
//! MFD keeps showing the right time with no software running. The host must
//! re-program it periodically: there is no RTC tick of its own.

use crate::protocol::cmd;
use crate::transport::{DeviceError, Transport};
use chrono::{Datelike, Local, Timelike, Utc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockFormat {
    H24 = 0,
    H12 = 1,
}

#[derive(Debug, Clone)]
pub struct Clock {
    hour: i32,
    minute: i32,
    day: i32,
    month: i32,
    year: i32,
    fmt: [ClockFormat; 3],
    offset: [i32; 3],
    time_dirty: bool,
    date_dirty: bool,
    offset_dirty: [bool; 2],
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock {
    pub fn new() -> Self {
        Self {
            hour: 0,
            minute: 0,
            day: 1,
            month: 1,
            year: 0,
            fmt: [ClockFormat::H24; 3],
            offset: [0; 3],
            time_dirty: false,
            date_dirty: false,
            offset_dirty: [false; 2],
        }
    }

    pub fn set_time(&mut self, hour: i32, minute: i32, fmt: ClockFormat) {
        let hour = hour.rem_euclid(24);
        let minute = minute.rem_euclid(60);
        if hour == self.hour && minute == self.minute && fmt == self.fmt[0] {
            return;
        }
        self.hour = hour;
        self.minute = minute;
        self.fmt[0] = fmt;
        self.time_dirty = true;
    }

    /// Offset clocks: index 1 -> clock 2, index 2 -> clock 3.
    pub fn set_offset(&mut self, index: usize, minutes: i32, fmt: ClockFormat) {
        if !(1..=2).contains(&index) {
            return;
        }
        let minutes = minutes.clamp(-1439, 1439);
        if self.offset[index] == minutes && self.fmt[index] == fmt {
            return;
        }
        self.offset[index] = minutes;
        self.fmt[index] = fmt;
        self.offset_dirty[index - 1] = true;
    }

    pub fn set_date(&mut self, day: i32, month: i32, year2digit: i32) {
        let day = day.clamp(1, 31);
        let month = month.clamp(1, 12);
        let year2 = year2digit.rem_euclid(100);
        if day == self.day && month == self.month && year2 == self.year {
            return;
        }
        self.day = day;
        self.month = month;
        self.year = year2;
        self.date_dirty = true;
    }

    /// Programs the base clock and date from the host clock.
    pub fn set_from_system(&mut self, local_time: bool) {
        if local_time {
            let now = Local::now();
            self.set_date(
                now.day() as i32,
                now.month() as i32,
                now.year().rem_euclid(100),
            );
            self.set_time(now.hour() as i32, now.minute() as i32, ClockFormat::H24);
        } else {
            let now = Utc::now();
            self.set_date(
                now.day() as i32,
                now.month() as i32,
                now.year().rem_euclid(100),
            );
            self.set_time(now.hour() as i32, now.minute() as i32, ClockFormat::H24);
        }
    }

    pub fn hour(&self) -> i32 {
        self.hour
    }
    pub fn minute(&self) -> i32 {
        self.minute
    }
    pub fn day(&self) -> i32 {
        self.day
    }
    pub fn month(&self) -> i32 {
        self.month
    }
    pub fn year(&self) -> i32 {
        self.year
    }
    pub fn offset(&self, index: usize) -> i32 {
        *self.offset.get(index).unwrap_or(&0)
    }
    pub fn format(&self, index: usize) -> ClockFormat {
        *self.fmt.get(index).unwrap_or(&ClockFormat::H24)
    }

    pub fn mark_dirty(&mut self) {
        self.time_dirty = true;
        self.date_dirty = true;
        self.offset_dirty = [true, true];
    }

    /// Packing for clock 1: `h24 << 15 | hour << 8 | minute`.
    pub fn clock1_value(&self) -> u16 {
        let h24 = if self.fmt[0] == ClockFormat::H12 {
            0x8000
        } else {
            0
        };
        h24 | (((self.hour & 0x7f) as u16) << 8) | (self.minute & 0xff) as u16
    }

    /// Packing for an offset clock: `h24 << 15 | negative << 10 | magnitude`.
    /// The packet only carries 10 bits, so out-of-range offsets fold by a whole
    /// day, flipping the sign when needed.
    pub fn offset_value(&self, index: usize) -> u16 {
        let mut off = self.offset(index);
        let mut negative = off < 0;
        let mut magnitude = off.abs();
        while magnitude > 1023 {
            magnitude -= 1440;
            if magnitude < 0 {
                magnitude = -magnitude;
                negative = !negative;
            }
        }
        off = magnitude;
        let h24 = if self.format(index) == ClockFormat::H12 {
            0x8000
        } else {
            0
        };
        h24 | (if negative { 0x0400 } else { 0 }) | (off as u16 & 0x03ff)
    }

    pub fn flush(&mut self, dev: &mut dyn Transport) -> Result<(), DeviceError> {
        if !dev.is_open() {
            return Err(DeviceError::Disconnected);
        }

        if self.date_dirty {
            let dm = ((self.month << 8) | self.day) as u16;
            dev.send(cmd::DATE_DAY_MONTH, dm)?;
            dev.send(cmd::DATE_YEAR, self.year as u16)?;
            self.date_dirty = false;
        }

        if self.time_dirty {
            dev.send(cmd::CLOCK1, self.clock1_value())?;
            self.time_dirty = false;
        }

        for idx in 1..=2 {
            if !self.offset_dirty[idx - 1] {
                continue;
            }
            let cmd_id = if idx == 1 {
                cmd::CLOCK2_OFFSET
            } else {
                cmd::CLOCK3_OFFSET
            };
            dev.send(cmd_id, self.offset_value(idx))?;
            self.offset_dirty[idx - 1] = false;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::RecordingTransport;

    #[test]
    fn clock1_packing() {
        let mut c = Clock::new();
        c.set_time(13, 45, ClockFormat::H24);
        assert_eq!(c.clock1_value(), (13 << 8) | 45);
        c.set_time(13, 45, ClockFormat::H12);
        assert_eq!(c.clock1_value(), 0x8000 | (13 << 8) | 45);
    }

    #[test]
    fn offsets_are_signed_and_folded() {
        let mut c = Clock::new();
        c.set_offset(1, 60, ClockFormat::H24);
        assert_eq!(c.offset_value(1), 60);
        c.set_offset(1, -60, ClockFormat::H24);
        assert_eq!(c.offset_value(1), 0x0400 | 60);
        // 1200 minutes is beyond the 10-bit field: it folds by a day to 240 and
        // the sign flips, so the packet reads -240.
        c.set_offset(2, 1200, ClockFormat::H24);
        assert_eq!(c.offset_value(2), 0x0400 | 240);
        // A negative offset that folds keeps the arithmetic exact.
        c.set_offset(2, -1200, ClockFormat::H24);
        assert_eq!(c.offset_value(2), 240);
    }

    #[test]
    fn date_and_time_are_written_once() {
        let mut c = Clock::new();
        c.set_date(29, 2, 24);
        c.set_time(9, 5, ClockFormat::H24);
        let mut t = RecordingTransport::new();
        c.flush(&mut t).unwrap();
        assert_eq!(
            t.sent,
            vec![(0xc4, (2 << 8) | 29), (0xc8, 24), (0xc0, (9 << 8) | 5)]
        );
        let mut t2 = RecordingTransport::new();
        c.flush(&mut t2).unwrap();
        assert!(t2.sent.is_empty());
    }

    #[test]
    fn out_of_range_input_is_normalised() {
        let mut c = Clock::new();
        c.set_time(25, 61, ClockFormat::H24);
        assert_eq!((c.hour(), c.minute()), (1, 1));
        c.set_date(40, 13, 130);
        assert_eq!((c.day(), c.month(), c.year()), (31, 12, 30));
    }
}
