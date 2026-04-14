use std::{num::NonZeroU8, time::Duration};

use nusb::{self, MaybeFuture};

use crate::memory::*;

#[derive(Clone, Debug)]
pub struct DfuInterface {
    config: u8,
    interface: u8,
    alt_setting: u8,
    layout: DfuMemory,
}

impl DfuInterface {
    pub(crate) fn from_parsed_layout(
        config: u8,
        interface: u8,
        alt_setting: u8,
        layout: DfuMemory,
    ) -> Self {
        Self {
            config,
            interface,
            alt_setting,
            layout,
        }
    }

    pub(crate) fn new(
        device: &nusb::Device,
        config: u8,
        interface: u8,
        alt_setting: u8,
        name_idx: NonZeroU8,
    ) -> Option<Self> {
        // Try to get string descriptor
        // On Linux, control transfers may not work (e.g., VirtualBox USB passthrough)
        // so we try the opened device's InterfaceInfo via sysfs first
        let intf_str = get_interface_string(device, config, interface, alt_setting, name_idx);

        let layout = parse_memory_layout(&intf_str?)?;
        Some(Self {
            config,
            interface,
            alt_setting,
            layout,
        })
    }

    pub fn config(&self) -> u8 {
        self.config
    }
    pub fn interface(&self) -> u8 {
        self.interface
    }
    pub fn alt_setting(&self) -> u8 {
        self.alt_setting
    }
    pub fn layout(&self) -> &DfuMemory {
        &self.layout
    }

    pub fn find_segments(
        &self,
        start_address: u32,
        end_address: Option<u32>,
    ) -> Vec<DfuMemSegment> {
        self.layout.find_segments(start_address, end_address)
    }

    pub fn get_erase_pages(&self, start_addr: u32, end_addr: u32) -> Vec<u32> {
        self.layout.get_erase_pages(start_addr, end_addr)
    }
}

fn get_interface_string(
    device: &nusb::Device,
    _config: u8,
    _interface: u8,
    _alt_setting: u8,
    name_idx: NonZeroU8,
) -> Option<String> {
    // Fallback: use control transfer
    get_string_descriptor(device, name_idx, crate::DEFAULT_TIMEOUT)
}

fn get_string_descriptor(
    device: &nusb::Device,
    desc_index: NonZeroU8,
    timeout: Duration,
) -> Option<String> {
    // Try to get supported languages first
    let languages = device
        .get_string_descriptor_supported_languages(timeout)
        .wait()
        .ok();

    let language = match languages {
        Some(mut langs) => langs
            .next()
            .unwrap_or(nusb::descriptors::language_id::US_ENGLISH),
        None => {
            // If supported languages query fails, fallback to US English
            log::debug!("  get_string_descriptor: supported languages query failed, using US_ENGLISH");
            nusb::descriptors::language_id::US_ENGLISH
        }
    };

    device
        .get_string_descriptor(desc_index, language, timeout)
        .wait()
        .ok()
}
