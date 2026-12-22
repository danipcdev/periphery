use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

use super::descriptor::HidDescriptorInfo;

nix::ioctl_readwrite_buf!(hid_set_feature, b'H', 0x06, u8);
nix::ioctl_readwrite_buf!(hid_get_feature, b'H', 0x07, u8);

/// Metadata for an enumerated Linux `/dev/hidrawN` interface.
#[derive(Debug, Clone)]
pub struct HidrawNode {
    pub dev_path: PathBuf,
    pub bus_type: u16,
    pub vid: u16,
    pub pid: u16,
    pub name: String,
    pub phys: String,
    pub descriptor: HidDescriptorInfo,
}

impl HidrawNode {
    pub fn is_usb(&self) -> bool {
        self.bus_type == 0x0003
    }
}

/// Abstract HID I/O transport so device drivers can be unit-tested without real hardware.
pub trait HidTransport {
    fn set_feature(&mut self, report: &[u8]) -> Result<()>;
    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>>;
    fn write_report(&mut self, report: &[u8]) -> Result<()>;
    fn read_report(&mut self, buf: &mut [u8], timeout: Duration) -> Result<Option<usize>>;
}

/// Real Linux `/dev/hidrawN` transport using non-blocking file I/O and `HIDIOC{S,G}FEATURE`.
pub struct LinuxHidraw {
    file: File,
    path: PathBuf,
}

impl LinuxHidraw {
    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc_o_nonblock())
            .open(path)
            .with_context(|| format!("Failed to open {}", path.display()))?;
        Ok(Self {
            file,
            path: path.to_path_buf(),
        })
    }

    pub fn drain_pending(&mut self) {
        let mut scratch = [0u8; 128];
        for _ in 0..16 {
            match self.file.read(&mut scratch) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }
}

fn libc_o_nonblock() -> i32 {
    // O_NONBLOCK on Linux x86_64/aarch64 is 0o4000 (0x800).
    // nix exposes it via OFlag::O_NONBLOCK if `fs` feature is enabled; using nix::fcntl or constant.
    0o4000
}

impl HidTransport for LinuxHidraw {
    fn set_feature(&mut self, report: &[u8]) -> Result<()> {
        let mut buf = report.to_vec();
        // SAFETY: `hid_set_feature` calls HIDIOCSFEATURE with a valid buffer slice and open hidraw fd.
        unsafe { hid_set_feature(self.file.as_raw_fd(), &mut buf) }
            .with_context(|| format!("HIDIOCSFEATURE failed on {}", self.path.display()))?;
        Ok(())
    }

    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; len.max(1)];
        buf[0] = report_id;
        // SAFETY: `hid_get_feature` calls HIDIOCGFEATURE with a valid buffer slice and open hidraw fd.
        let n = unsafe { hid_get_feature(self.file.as_raw_fd(), &mut buf) }
            .with_context(|| format!("HIDIOCGFEATURE failed on {}", self.path.display()))?;
        if n >= 0 && (n as usize) <= buf.len() {
            buf.truncate(n as usize);
        }
        Ok(buf)
    }

    fn write_report(&mut self, report: &[u8]) -> Result<()> {
        self.file
            .write_all(report)
            .with_context(|| format!("HID write failed on {}", self.path.display()))?;
        Ok(())
    }

    fn read_report(&mut self, buf: &mut [u8], timeout: Duration) -> Result<Option<usize>> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            let millis = remaining.as_millis().min(u16::MAX as u128) as u16;
            let mut fds = [PollFd::new(self.file.as_fd(), PollFlags::POLLIN)];
            let ready = poll(&mut fds, PollTimeout::from(millis))
                .with_context(|| format!("poll failed on {}", self.path.display()))?;
            if ready == 0 {
                return Ok(None);
            }
            match self.file.read(buf) {
                Ok(0) => return Ok(None),
                Ok(n) => return Ok(Some(n)),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
                Err(err) => {
                    return Err(err)
                        .with_context(|| format!("HID read failed on {}", self.path.display()));
                }
            }
        }
    }
}

/// Enumerate all Linux `hidraw` devices under `/sys/class/hidraw`.
pub fn enumerate_hidraw_nodes() -> Vec<HidrawNode> {
    enumerate_hidraw_nodes_in(Path::new("/sys/class/hidraw"), Path::new("/dev"))
}

fn enumerate_hidraw_nodes_in(sys_root: &Path, dev_root: &Path) -> Vec<HidrawNode> {
    let Ok(entries) = fs::read_dir(sys_root) else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        if !name_str.starts_with("hidraw") {
            continue;
        }
        let sys_dir = entry.path();
        let Ok(uevent) = fs::read_to_string(sys_dir.join("device/uevent")) else {
            continue;
        };
        let Some((bus_type, vid, pid, hid_name, phys)) = parse_hid_uevent(&uevent) else {
            continue;
        };
        let descriptor = fs::read(sys_dir.join("device/report_descriptor"))
            .map(|raw| HidDescriptorInfo::parse(&raw))
            .unwrap_or_default();

        nodes.push(HidrawNode {
            dev_path: dev_root.join(name_str),
            bus_type,
            vid,
            pid,
            name: hid_name,
            phys,
            descriptor,
        });
    }
    nodes.sort_by(|a, b| a.dev_path.cmp(&b.dev_path));
    nodes
}

fn parse_hid_uevent(uevent: &str) -> Option<(u16, u16, u16, String, String)> {
    let mut hid_id = None;
    let mut hid_name = String::new();
    let mut hid_phys = String::new();

    for line in uevent.lines() {
        if let Some(v) = line.strip_prefix("HID_ID=") {
            hid_id = Some(v.trim());
        } else if let Some(v) = line.strip_prefix("HID_NAME=") {
            hid_name = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("HID_PHYS=") {
            hid_phys = v.trim().to_string();
        }
    }

    let mut parts = hid_id?.split(':');
    let bus = u16::from_str_radix(parts.next()?, 16).ok()?;
    let vid = u16::from_str_radix(parts.next()?, 16).ok()?;
    let pid = u16::from_str_radix(parts.next()?, 16).ok()?;
    Some((bus, vid, pid, hid_name, hid_phys))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_hid_uevent() {
        let uevent = "\
DRIVER=hid-generic
HID_ID=0003:00005253:00001021
HID_NAME=RealTek MCHOSE A7 Pro
HID_PHYS=usb-0000:00:14.0-1/input2
HID_UNIQ=0123456789
";
        let (bus, vid, pid, name, phys) = parse_hid_uevent(uevent).unwrap();
        assert_eq!(bus, 0x0003);
        assert_eq!(vid, 0x5253);
        assert_eq!(pid, 0x1021);
        assert_eq!(name, "RealTek MCHOSE A7 Pro");
        assert_eq!(phys, "usb-0000:00:14.0-1/input2");
    }
}
