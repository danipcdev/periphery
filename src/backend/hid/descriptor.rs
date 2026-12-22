use std::collections::BTreeSet;

/// Parsed top-level metadata from a raw USB HID report descriptor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HidDescriptorInfo {
    pub usage_pages: BTreeSet<u16>,
    pub report_ids: BTreeSet<u8>,
}

impl HidDescriptorInfo {
    /// Parse a standard HID report descriptor byte slice to extract all declared Usage Pages
    /// (Global item tag 0x0) and Report IDs (Global item tag 0x8).
    pub fn parse(bytes: &[u8]) -> Self {
        let mut info = Self::default();
        let mut idx = 0;

        while idx < bytes.len() {
            let prefix = bytes[idx];
            idx += 1;

            // Long item (0xFE): next byte is data size, following byte is long item tag.
            if prefix == 0xFE {
                if idx + 1 >= bytes.len() {
                    break;
                }
                let data_len = bytes[idx] as usize;
                idx = idx.saturating_add(2 + data_len);
                continue;
            }

            let size_code = prefix & 0x03;
            let data_len = match size_code {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 4,
                _ => unreachable!(),
            };

            if idx + data_len > bytes.len() {
                break;
            }

            let item_type = (prefix >> 2) & 0x03;
            let tag = (prefix >> 4) & 0x0F;
            let data = &bytes[idx..idx + data_len];
            idx += data_len;

            // Type 1 == Global item
            if item_type == 1 {
                match tag {
                    // Usage Page
                    0x0 => {
                        let page = match data.len() {
                            1 => u16::from(data[0]),
                            2 => u16::from_le_bytes([data[0], data[1]]),
                            4 => u16::from_le_bytes([data[0], data[1]]),
                            _ => continue,
                        };
                        info.usage_pages.insert(page);
                    }
                    // Report ID
                    0x8 => {
                        if let Some(&id) = data.first() {
                            info.report_ids.insert(id);
                        }
                    }
                    _ => {}
                }
            }
        }

        info
    }

    pub fn has_usage_page(&self, page: u16) -> bool {
        self.usage_pages.contains(&page)
    }

    pub fn has_report_id(&self, id: u8) -> bool {
        self.report_ids.contains(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn parses_real_mchose_a7_pro_vendor_descriptor() {
        // Real hidraw2 report_descriptor from MCHOSE A7 Pro (5253:1021)
        let bytes = decode_hex(
            "060bff0a0401a101150026ff007508953c852a096082020109619202010962b20201\
             852b0965b20201170000008027ffffff7f75209504852c196629698102852d198a298d\
             8102198e29919102c00601ff0901a1018511190029ff150026ff007508951409209102\
             092181000922b1028512190029ff150026ff007508954009239102092481000925b102\
             8513190029ff150026ff007508951481008514190029ff150026ff0075089514092691\
             02092781000928b102c0",
        );
        let parsed = HidDescriptorInfo::parse(&bytes);
        assert!(parsed.has_usage_page(0xFF0B));
        assert!(parsed.has_usage_page(0xFF01));
        assert!(parsed.has_report_id(0x11));
        assert!(parsed.has_report_id(0x12));
        assert!(parsed.has_report_id(0x13));
        assert!(parsed.has_report_id(0x14));
    }

    #[test]
    fn parses_real_asus_rog_cetra_open_descriptor() {
        // Real hidraw6 report_descriptor from ASUS ROG Cetra Open (0b05:1cac)
        let bytes = decode_hex(
            "050c0901a101850c1500250109e909ea09e209cd09b509b609b009b1750195088102c0\
             0613ff0901a101150026ff00850609007508953d9102850709007508953d8102851409\
             007508953db20201c00600ff0901a101150026ff0085cc09017508953f910285cc0901\
             7508953f8102c0",
        );
        let parsed = HidDescriptorInfo::parse(&bytes);
        assert!(parsed.has_usage_page(0xFF13));
        assert!(parsed.has_usage_page(0xFF00));
        assert!(parsed.has_report_id(0x06));
        assert!(parsed.has_report_id(0x07));
        assert!(parsed.has_report_id(0xCC));
    }

    #[test]
    fn parses_real_8bitdo_ultimate_2_descriptor() {
        // Real hidraw12 report_descriptor from 8BitDo Ultimate 2 (2dc8:6013)
        let bytes = decode_hex(
            "06a0ff0901a1018502150026ff00190129027508953f81028581150026ff00190129027508953f9102c0",
        );
        let parsed = HidDescriptorInfo::parse(&bytes);
        assert!(parsed.has_usage_page(0xFFA0));
        assert!(parsed.has_report_id(0x02));
        assert!(parsed.has_report_id(0x81));
    }
}
