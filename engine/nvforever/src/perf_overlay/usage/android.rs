//! Android's optional system counters and its per-process readings (#5128).

use std::path::{Path, PathBuf};
use std::{fs, io};

use super::{cpu_percent, cpu_ticks};

fn machine_percent(last: &mut Option<(u64, u64)>, stat: io::Result<&str>) -> Option<f32> {
    let now = stat.ok().and_then(cpu_ticks);
    let before = std::mem::replace(last, now);
    cpu_percent(before?, now?)
}

fn working_set_mb(status: &str) -> Option<u64> {
    let kb = |key| {
        let line = status.lines().find_map(|line| line.strip_prefix(key))?;
        let mut fields = line.split_whitespace();
        let value = fields.next()?.parse::<u64>().ok()?;
        (fields.next()? == "kB").then_some(value)
    };
    // Linux procfs counts shared memory in VmRSS. Include it in the fallback where exported.
    let rss = kb("VmRSS:").or_else(|| {
        kb("RssAnon:")?
            .checked_add(kb("RssFile:")?)?
            .checked_add(kb("RssShmem:").unwrap_or(0))
    })?;
    Some(rss / 1024)
}

/// KGSL publishes busy and total deltas accumulated within the last driver interval.
fn adreno_percent(text: &str) -> Option<f32> {
    let mut fields = text.split_whitespace();
    let busy = fields.next()?.parse::<u64>().ok()?;
    let total = fields.next()?.parse::<u64>().ok()?;
    (fields.next().is_none() && total > 0).then(|| (100.0 * busy as f32 / total as f32).min(100.0))
}

/// A GPU device's utilization attribute is a percentage. Some drivers add a percent sign.
fn utilization_percent(text: &str) -> Option<f32> {
    let text = text.trim();
    let value = text.strip_suffix('%').unwrap_or(text).trim().parse::<f32>().ok()?;
    (value.is_finite() && value >= 0.0).then(|| value.min(100.0))
}

/// Rockchip devfreq reports load and the current clock together. Some devfreq drivers
/// report only the percentage.
fn devfreq_load_percent(text: &str) -> Option<f32> {
    let text = text.trim();
    let Some((load, clock)) = text.split_once('@') else {
        return utilization_percent(text);
    };
    clock.strip_suffix("Hz")?.parse::<u64>().ok()?;
    let load = load.parse::<u64>().ok()?;
    Some(load.min(100) as f32)
}

fn gpu_device_name(name: &str) -> bool {
    let device = name.rsplit_once('.')
        .filter(|(_, suffix)| !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit()))
        .map_or(name, |(device, _)| device);
    matches!(device, "gpu" | "mali") || device.ends_with(".gpu") || device.ends_with(".mali")
}

fn gpu_devices(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| gpu_device_name(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
}

fn gpu_percent(sys: &Path) -> Option<f32> {
    let read = |path: &Path, parse: fn(&str) -> Option<f32>| parse(&fs::read_to_string(path).ok()?);
    read(&sys.join("class/kgsl/kgsl-3d0/gpubusy"), adreno_percent)
        .or_else(|| {
            // Pixel attaches utilization to the GPU's platform device even without devfreq.
            gpu_devices(&sys.join("devices/platform"))
                .chain(gpu_devices(&sys.join("bus/platform/devices")))
                .filter_map(|dir| read(&dir.join("utilization"), utilization_percent))
                .reduce(f32::max)
        })
        .or_else(|| {
            gpu_devices(&sys.join("class/devfreq"))
                .filter_map(|dir| {
                    read(&dir.join("load"), devfreq_load_percent)
                        .or_else(|| read(&dir.join("utilization"), utilization_percent))
                        .or_else(|| read(&dir.join("device/utilization"), utilization_percent))
                })
                .reduce(f32::max)
        })
}

#[cfg(target_os = "android")]
mod platform {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::super::{step, Baselines, Shared, Source};
    use super::{gpu_percent, machine_percent, working_set_mb};

    pub(super) fn run(shared: &Shared) {
        const PERIOD: Duration = Duration::from_secs(1);
        let mut src = Counters { cpu: None, start: Instant::now() };
        let mut baselines = Baselines::default();
        loop {
            let collected = step(shared, &mut baselines, &mut src);
            std::thread::sleep(if collected { PERIOD } else { PERIOD / 4 });
        }
    }

    struct Counters {
        cpu: Option<(u64, u64)>,
        start: Instant,
    }

    impl Source for Counters {
        fn machine_cpu(&mut self) -> Option<f32> {
            let stat = fs::read_to_string("/proc/stat");
            machine_percent(&mut self.cpu, stat.as_deref().map_err(|e| e.kind().into()))
        }

        fn gpu(&mut self) -> Option<f32> {
            gpu_percent(Path::new("/sys"))
        }

        fn forget(&mut self, cpu: bool, _gpu: bool) {
            if cpu {
                self.cpu = None;
            }
        }

        fn process_cpu_secs(&mut self) -> Option<f64> {
            crate::profile::process_cpu_secs()
        }

        fn working_set_mb(&mut self) -> Option<u64> {
            working_set_mb(&fs::read_to_string("/proc/self/status").ok()?)
        }

        fn now(&mut self) -> f64 {
            self.start.elapsed().as_secs_f64()
        }
    }
}

#[cfg(target_os = "android")]
pub(super) fn run(shared: &super::Shared) {
    platform::run(shared);
}

#[cfg(test)]
mod tests {
    use super::super::{step, Baselines, Shared, Source, Usage};
    use super::*;

    #[test]
    fn rss_uses_vm_rss_then_resident_components() {
        let components = "RssAnon: 1536 kB\nRssFile: 512 kB\n";
        assert_eq!(working_set_mb(&format!("VmRSS: 8192 kB\n{components}")), Some(8));
        assert_eq!(working_set_mb(components), Some(2));
        assert_eq!(working_set_mb(&format!("{components}RssShmem: 1024 kB\n")), Some(3));
        assert_eq!(working_set_mb("VmSize: 8192 kB\nVmRSS: 1024 bytes\nRssAnon: 1024 kB"), None);
        assert_eq!(working_set_mb("VmRSS: 0 kB"), Some(0));
    }

    #[test]
    fn proc_stat_needs_two_reads_and_starts_over_after_access_is_denied() {
        let mut last = None;
        assert_eq!(machine_percent(&mut last, Ok("cpu 10 0 0 90 0 0 0 0 20 0")), None);
        assert_eq!(machine_percent(&mut last, Ok("cpu 70 0 0 130 0 0 0 0 20 0")), Some(60.0));
        assert_eq!(machine_percent(&mut last, Err(io::ErrorKind::PermissionDenied.into())), None);
        assert_eq!(machine_percent(&mut last, Ok("cpu 80 0 0 140 0 0 0 0")), None);
        assert_eq!(machine_percent(&mut last, Ok("cpu 80 0 0 140 0 0 0 0")), None);
        assert_eq!(machine_percent(&mut last, Ok("cpu 10 0 0 10 0 0 0 0")), None);
        assert_eq!(machine_percent(&mut last, Ok("cpu 80 0 0 20 0 0 0 0")), Some(87.5));
    }

    #[test]
    fn adreno_intervals_are_read_independently_and_bounded() {
        assert_eq!(adreno_percent("15 20\n"), Some(75.0));
        assert_eq!(adreno_percent("3 10\n"), Some(30.0));
        assert_eq!(adreno_percent("3 10\n"), Some(30.0));
        assert_eq!(adreno_percent("10 4"), Some(100.0));
        assert_eq!(adreno_percent("0 20"), Some(0.0));
        assert_eq!(adreno_percent("0 0"), None);
        assert_eq!(adreno_percent("-1 20"), None);
        assert_eq!(adreno_percent("1 2 3"), None);
    }

    #[test]
    fn pixel_utilization_reads_plain_percent_and_rejects_invalid_values() {
        assert_eq!(utilization_percent("40\n"), Some(40.0));
        assert_eq!(utilization_percent("66.5 %\n"), Some(66.5));
        assert_eq!(utilization_percent("110"), Some(100.0));
        for invalid in ["", "-1", "NaN", "inf", "30 MHz", "42@800000000Hz"] {
            assert_eq!(utilization_percent(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn devfreq_load_reads_rockchip_and_plain_percent_formats() {
        assert_eq!(devfreq_load_percent("42@800000000Hz\n"), Some(42.0));
        assert_eq!(devfreq_load_percent("0@0Hz"), Some(0.0));
        assert_eq!(devfreq_load_percent("101@800000000Hz"), Some(100.0));
        assert_eq!(devfreq_load_percent("33 %"), Some(33.0));
        for invalid in ["", "-1@800000000Hz", "42@800MHz", "42@xyzHz", "42@Hz", "42@800000000Hz extra"] {
            assert_eq!(devfreq_load_percent(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn gpu_probe_reads_platform_and_devfreq_paths_and_skips_invalid_or_unreadable_nodes() {
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = std::env::temp_dir().join(format!(
            "nvf-android-gpu-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        fs::create_dir(&root).unwrap();
        let fixture = Fixture(root);
        let write = |path: &str, contents: &str| {
            let path = fixture.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        };

        // A directory standing in for a counter errors on read on all test platforms.
        fs::create_dir_all(fixture.0.join("devices/platform/1000.mali/utilization")).unwrap();
        write("devices/platform/2000.gpu/utilization", "N/A");
        write("class/devfreq/gpu-bw/load", "99@800000000Hz");
        assert_eq!(gpu_percent(&fixture.0), None);

        write("devices/platform/2000.gpu/utilization", "39");
        assert_eq!(gpu_percent(&fixture.0), Some(39.0));
        write("devices/platform/2000.gpu/utilization", "N/A");
        write("class/devfreq/3000.gpu/load", "42@800000000Hz");
        assert_eq!(gpu_percent(&fixture.0), Some(42.0));
        write("class/devfreq/3000.gpu/load", "42@badHz");
        write("class/devfreq/3000.gpu/device/utilization", "44");
        assert_eq!(gpu_percent(&fixture.0), Some(44.0));
        write("class/devfreq/3000.gpu/utilization", "46");
        assert_eq!(gpu_percent(&fixture.0), Some(46.0));

        write("devices/platform/2000.gpu/utilization", "39");
        assert_eq!(gpu_percent(&fixture.0), Some(39.0));
        write("bus/platform/devices/4000.mali/utilization", "55");
        assert_eq!(gpu_percent(&fixture.0), Some(55.0));
        write("class/kgsl/kgsl-3d0/gpubusy", "15 20");
        assert_eq!(gpu_percent(&fixture.0), Some(75.0));
        write("class/kgsl/kgsl-3d0/gpubusy", "0 0");
        assert_eq!(gpu_percent(&fixture.0), Some(55.0));
    }

    #[test]
    fn denied_system_cpu_leaves_process_cores_and_rss_available() {
        struct Mock {
            now: f64,
        }

        impl Source for Mock {
            fn machine_cpu(&mut self) -> Option<f32> {
                machine_percent(&mut None, Err(io::ErrorKind::PermissionDenied.into()))
            }
            fn gpu(&mut self) -> Option<f32> {
                adreno_percent("3 10")
            }
            fn forget(&mut self, _cpu: bool, _gpu: bool) {}
            fn process_cpu_secs(&mut self) -> Option<f64> {
                Some(self.now * 1.5)
            }
            fn working_set_mb(&mut self) -> Option<u64> {
                working_set_mb("VmRSS: 2048 kB")
            }
            fn now(&mut self) -> f64 {
                self.now += 1.0;
                self.now
            }
        }

        let shared = Shared::new();
        shared.set_want(true, true, true, true);
        shared.show();
        let mut baseline = Baselines::default();
        let mut src = Mock { now: 0.0 };
        let first = Usage { cpu: None, gpu: Some(30.0), gpu_game: false, cores: None, ram_mb: Some(2) };
        assert!(step(&shared, &mut baseline, &mut src));
        assert_eq!(shared.read(), first);
        assert!(step(&shared, &mut baseline, &mut src));
        assert_eq!(shared.read(), Usage { cores: Some(1.5), ..first });
        shared.hide();
        shared.show();
        assert!(step(&shared, &mut baseline, &mut src));
        assert_eq!(shared.read(), first);
    }
}
