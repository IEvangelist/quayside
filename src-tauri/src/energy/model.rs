//! The power model: what a share of the processor's time costs in watts.
//!
//! A processor's power rises with its load along the curve Teads measured with RAPL across server
//! processors, which Boavizta uses for every processor: 12% of its rated power at idle, 32% at 10%
//! load, 75% at 50% and 102% at full load (Benjamin Davy, "Building an AWS EC2 Carbon Emissions
//! Dataset", Teads Engineering, 2021:
//! https://medium.com/teads-engineering/building-an-aws-ec2-carbon-emissions-dataset-3f0fd76c98ac).
//!
//! Until something measures it, the rated power is a processor's base power by the kind of
//! computer: 28 W for a laptop, the Processor Base Power of Intel's Core Ultra 7 155H
//! (https://www.intel.com/content/www/us/en/products/sku/236847/intel-core-ultra-7-processor-155h-24m-cache-up-to-4-80-ghz/specifications.html)
//! and the default TDP of AMD's Ryzen AI 7 PRO 350
//! (https://www.amd.com/en/products/processors/laptop/ryzen-pro/ai-300-series/amd-ryzen-ai-7-pro-350.html);
//! 65 W for a desktop, the Processor Base Power of Intel's Core i5-14400
//! (https://www.intel.com/content/www/us/en/products/sku/236788/intel-core-i5-processor-14400-20m-cache-up-to-4-70-ghz/specifications.html).
//!
//! What a container or an engine costs is the part of that power its work adds over idle, shared
//! by CPU time, the way Kepler and Scaphandre share what RAPL measures. Idle power is nobody's.
//!
//! A measured source corrects the rated power: the processor's own energy counter (RAPL, on Linux
//! when it's readable) directly, and the battery's discharge rate (Windows) by how the draw moves
//! with the load. macOS counts each process's energy itself, so engines there use its counters.

use serde::Serialize;

/// The share of rated power at each load, where load is the fraction of every CPU busy.
pub const CURVE: [(f64, f64); 4] = [(0.0, 0.12), (0.10, 0.32), (0.50, 0.75), (1.0, 1.02)];

/// A laptop processor's base power: Intel's Core Ultra 7 155H and AMD's Ryzen AI 7 PRO 350.
pub const LAPTOP_W: f64 = 28.0;
/// A desktop processor's base power: Intel's Core i5-14400.
pub const DESKTOP_W: f64 = 65.0;

/// A measured rated power is believed only within this factor of the kind's figure: a reading
/// outside it is a bad reading, not a processor.
const PLAUSIBLE: (f64, f64) = (0.3, 4.0);
/// Readings it takes to fit the battery's draw, and how far the load has to move across them
/// (in the curve's units) to tell the processor from the rest of the computer.
const BATTERY_READINGS: usize = 12;
const BATTERY_SPREAD: f64 = 0.05;
/// How closely the draw has to follow the load (R²) for the fit to count.
const BATTERY_FIT: f64 = 0.5;

/// The share of rated power at `load`, from 0 (idle) to 1 (every CPU busy).
pub fn curve(load: f64) -> f64 {
    let load = if load.is_finite() { load.clamp(0.0, 1.0) } else { 0.0 };
    CURVE
        .windows(2)
        .find(|w| load <= w[1].0)
        .map(|w| {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            y0 + (y1 - y0) * (load - x0) / (x1 - x0)
        })
        .unwrap_or(CURVE[3].1)
}

/// What kind of computer this is, which picks the processor's base power.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DeviceClass {
    /// It has a battery.
    Laptop,
    Desktop,
}

impl DeviceClass {
    pub fn base_w(self) -> f64 {
        match self {
            DeviceClass::Laptop => LAPTOP_W,
            DeviceClass::Desktop => DESKTOP_W,
        }
    }
}

/// What corrected the rated power.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Calibration {
    /// How the battery's discharge rate moves with the load.
    Battery,
    /// The processor's own energy counter.
    Rapl,
}

/// This computer's processor, as the model sees it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub class: DeviceClass,
    /// Logical CPUs.
    pub cpus: u32,
    /// The power at full load the model uses now: the kind's figure, or a measured one.
    pub rated_w: f64,
    pub calibrated: Option<Calibration>,
}

impl Device {
    pub fn new(class: DeviceClass, cpus: u32) -> Device {
        Device { class, cpus: cpus.max(1), rated_w: class.base_w(), calibrated: None }
    }

    fn count(&self) -> f64 {
        f64::from(self.cpus.max(1))
    }

    /// Watts the processor draws with `busy` CPUs' worth of work.
    pub fn power(&self, busy: f64) -> f64 {
        self.rated_w * curve(busy / self.count())
    }

    /// The part of that the work adds over idle.
    pub fn load_power(&self, busy: f64) -> f64 {
        self.power(busy) - self.power(0.0)
    }

    /// What one busy CPU costs while `host_busy` CPUs are busy across the computer: the load's power
    /// shared by CPU time. On a computer that's all but idle, the curve's first step, so a lone
    /// container's work still costs what it adds.
    pub fn watts_per_cpu(&self, host_busy: f64) -> f64 {
        let busy = if host_busy.is_finite() { host_busy.clamp(0.0, self.count()) } else { 0.0 };
        if busy < 0.05 {
            let ((x0, y0), (x1, y1)) = (CURVE[0], CURVE[1]);
            return self.rated_w * (y1 - y0) / (x1 - x0) / self.count();
        }
        self.load_power(busy) / busy
    }

    /// The watts of `busy` CPUs' worth of work while `host_busy` CPUs are busy in all.
    pub fn share(&self, busy: f64, host_busy: f64) -> f64 {
        let busy = if busy.is_finite() { busy.max(0.0) } else { 0.0 };
        busy * self.watts_per_cpu(if host_busy.is_finite() { host_busy.max(busy) } else { busy })
    }

    /// Uses a measured rated power, or goes back to the kind's figure.
    pub fn calibrate(&mut self, measured: Option<(Calibration, f64)>) {
        match measured {
            Some((how, rated)) => {
                self.rated_w = rated;
                self.calibrated = Some(how);
            }
            None => {
                self.rated_w = self.class.base_w();
                self.calibrated = None;
            }
        }
    }
}

fn plausible(class: DeviceClass, rated: f64) -> Option<f64> {
    let base = class.base_w();
    (rated.is_finite() && rated >= base * PLAUSIBLE.0 && rated <= base * PLAUSIBLE.1).then_some(rated)
}

/// The rated power that package power readings imply: each reading's watts over the curve at its
/// load, the median of them. Readings are (CPUs busy across the computer, package watts).
pub fn from_package(device: &Device, readings: &[(f64, f64)]) -> Option<f64> {
    let mut implied: Vec<f64> = readings
        .iter()
        .filter(|(busy, watts)| busy.is_finite() && watts.is_finite() && *watts > 0.0)
        .map(|(busy, watts)| watts / curve(busy / device.count()))
        .collect();
    if implied.len() < 3 {
        return None;
    }
    implied.sort_by(f64::total_cmp);
    plausible(device.class, implied[implied.len() / 2])
}

/// The rated power that the battery's discharge rate implies: the slope of the computer's draw
/// against the curve, fit over readings whose load moved enough to tell. The rest of the draw (the
/// screen, the disk, the radios) is what's left at idle. Readings are (CPUs busy across the
/// computer, watts drawn from the battery).
pub fn from_battery(device: &Device, readings: &[(f64, f64)]) -> Option<f64> {
    let points: Vec<(f64, f64)> = readings
        .iter()
        .filter(|(busy, watts)| busy.is_finite() && watts.is_finite() && *watts > 0.0)
        .map(|(busy, watts)| (curve(busy / device.count()), *watts))
        .collect();
    if points.len() < BATTERY_READINGS {
        return None;
    }
    let n = points.len() as f64;
    let (mean_x, mean_y) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in &points {
        sxx += (x - mean_x).powi(2);
        sxy += (x - mean_x) * (y - mean_y);
        syy += (y - mean_y).powi(2);
    }
    let lowest = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let highest = points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    if highest - lowest < BATTERY_SPREAD || sxx <= 0.0 || syy <= 0.0 {
        return None;
    }
    let fit = sxy * sxy / (sxx * syy);
    if fit < BATTERY_FIT {
        return None;
    }
    plausible(device.class, sxy / sxx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, within: f64) -> bool {
        (a - b).abs() <= within
    }

    #[test]
    fn the_curve_follows_teads_points_and_stays_in_range() {
        for (load, share) in CURVE {
            assert!(close(curve(load), share, 1e-12), "{load}");
        }
        assert!(close(curve(0.05), 0.22, 1e-12), "halfway up the first step");
        assert!(close(curve(0.30), 0.535, 1e-12));
        assert_eq!(curve(-1.0), 0.12, "below idle is idle");
        assert_eq!(curve(7.0), 1.02, "past every CPU is full load");
        assert_eq!(curve(f64::NAN), 0.12);
        assert!(CURVE.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1), "it only rises");
    }

    #[test]
    fn a_laptop_and_a_desktop_start_from_their_base_power() {
        let laptop = Device::new(DeviceClass::Laptop, 16);
        assert_eq!((laptop.rated_w, laptop.calibrated), (28.0, None));
        assert!(close(laptop.power(0.0), 3.36, 1e-9), "12% of 28 W at idle");
        assert!(close(laptop.power(16.0), 28.56, 1e-9), "102% at full load");
        assert_eq!(Device::new(DeviceClass::Desktop, 0).cpus, 1, "never zero CPUs");
        assert_eq!(Device::new(DeviceClass::Desktop, 8).rated_w, 65.0);
    }

    #[test]
    fn work_is_charged_what_it_adds_shared_by_cpu_time() {
        let laptop = Device::new(DeviceClass::Laptop, 16);
        // One busy CPU of sixteen: 6.25% load, 24.5% of 28 W against 12% idle.
        assert!(close(laptop.load_power(1.0), 3.5, 1e-9));
        assert!(close(laptop.watts_per_cpu(1.0), 3.5, 1e-9));
        // A VM at a quarter of a CPU while one CPU is busy in all gets a quarter of what that adds.
        assert!(close(laptop.share(0.25, 1.0), 0.875, 1e-9));
        // On an idle computer the first step's slope applies: 28 W × 2.0 / 16.
        assert!(close(laptop.watts_per_cpu(0.0), 3.5, 1e-9));
        assert!(close(laptop.watts_per_cpu(0.049), laptop.watts_per_cpu(0.05), 1e-9), "no jump where the slope takes over");
        // A busier computer costs less per CPU: the curve flattens.
        assert!(laptop.watts_per_cpu(8.0) < laptop.watts_per_cpu(1.0));
        // A subject can't be busier than the computer it runs on.
        assert!(close(laptop.share(2.0, 0.5), laptop.share(2.0, 2.0), 1e-12));
        assert_eq!(laptop.share(-1.0, 1.0), 0.0);
        assert_eq!(laptop.share(f64::NAN, 1.0), 0.0);
        // Every CPU busy costs the load's whole power.
        assert!(close(laptop.share(16.0, 16.0), laptop.load_power(16.0), 1e-9));
    }

    #[test]
    fn package_readings_set_the_rated_power() {
        let laptop = Device::new(DeviceClass::Laptop, 8);
        // A 15 W processor: its package draws 15 W × curve(load) at each load, with one bad reading.
        let readings: Vec<(f64, f64)> = [0.1, 0.4, 1.0, 2.0, 0.2].iter().map(|b| (*b, 15.0 * curve(b / 8.0))).chain([(0.3, 0.0)]).collect();
        let rated = from_package(&laptop, &readings).unwrap();
        assert!(close(rated, 15.0, 1e-9), "{rated}");
        assert_eq!(from_package(&laptop, &readings[..2]), None, "two readings aren't enough");
        assert_eq!(from_package(&laptop, &[(1.0, 900.0), (1.0, 900.0), (1.0, 900.0)]), None, "not a laptop processor");
    }

    #[test]
    fn the_battery_calibrates_only_when_the_load_moved_and_the_draw_followed() {
        let laptop = Device::new(DeviceClass::Laptop, 16);
        // A 20 W processor in a laptop whose screen and radios draw 6 W, read as the load moves.
        let busy = [0.2, 0.5, 1.0, 2.0, 3.0, 4.0, 2.5, 1.5, 0.8, 0.3, 3.5, 1.2, 0.6];
        let noise = [0.1, -0.2, 0.15, -0.05, 0.2, -0.1, 0.0, 0.05, -0.15, 0.1, -0.05, 0.12, -0.08];
        let readings: Vec<(f64, f64)> = busy.iter().zip(noise).map(|(b, n)| (*b, 6.0 + 20.0 * curve(b / 16.0) + n)).collect();
        let rated = from_battery(&laptop, &readings).unwrap();
        assert!(close(rated, 20.0, 1.0), "{rated}");

        let steady: Vec<(f64, f64)> = (0..20).map(|i| (0.5 + f64::from(i % 2) * 0.01, 9.0 + f64::from(i % 3) * 0.2)).collect();
        assert_eq!(from_battery(&laptop, &steady), None, "a load that hardly moved can't tell the processor from the screen");
        let scattered: Vec<(f64, f64)> =
            busy.iter().zip([14.0, 6.0, 11.0, 7.0, 13.0, 6.5, 12.0, 6.2, 10.0, 7.1, 8.0, 12.5, 6.8]).map(|(b, w)| (*b, w)).collect();
        assert_eq!(from_battery(&laptop, &scattered), None, "a draw that doesn't follow the load");
        assert_eq!(from_battery(&laptop, &readings[..6]), None, "too few readings");
    }

    #[test]
    fn calibrating_and_going_back() {
        let mut laptop = Device::new(DeviceClass::Laptop, 16);
        laptop.calibrate(Some((Calibration::Rapl, 17.5)));
        assert_eq!((laptop.rated_w, laptop.calibrated), (17.5, Some(Calibration::Rapl)));
        laptop.calibrate(None);
        assert_eq!((laptop.rated_w, laptop.calibrated), (28.0, None));
    }
}
