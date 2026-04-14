use std::num::NonZeroU8;

use nusb::{self, MaybeFuture};

use crate::{DfuConnection, DfuError, descriptor::*, interface::*};

const DFU_CLASS: u8 = 0xFE;
const DFU_SUBCLASS: u8 = 0x1;

/// DFU device representation
#[derive(Clone)]
pub struct DfuDevice {
    dev: nusb::DeviceInfo,
    interfaces: Vec<DfuInterface>,
}

impl DfuDevice {
    fn from_device_info(
        device: nusb::DeviceInfo,
    ) -> Result<Option<Self>, DfuError> {
        let open_dev: nusb::Device = device.open().wait()?;
        
        // On Linux, try to get interface string from sysfs via InterfaceInfo
        // This avoids control transfers which may fail in some environments
        // (e.g., VirtualBox USB passthrough)
        #[cfg(target_os = "linux")]
        {
            // Get the DFU interface string from sysfs
            let dfu_interface_str = device
                .interfaces()
                .find(|intf_info| {
                    intf_info.class() == DFU_CLASS && intf_info.subclass() == DFU_SUBCLASS
                })
                .and_then(|intf_info| {
                    intf_info.interface_string()
                });
            
            // If we got the string from sysfs, use it for all alternate settings
            if let Some(layout_str) = dfu_interface_str {
                if let Some(layout) = crate::memory::parse_memory_layout(layout_str) {
                    // Get all alternate settings from the opened device
                    let dfu_interfaces: Vec<DfuInterface> = open_dev
                        .configurations()
                        .flat_map({
                            let layout = layout.clone();
                            move |configuration| {
                            let config = configuration.configuration_value();
                            let layout = layout.clone();
                            configuration.interface_alt_settings().filter_map(
                                move |alt_setting| {
                                    if alt_setting.class() != DFU_CLASS
                                        || alt_setting.subclass() != DFU_SUBCLASS
                                    {
                                        None
                                    } else {
                                        Some(DfuInterface::from_parsed_layout(
                                            config,
                                            alt_setting.interface_number(),
                                            alt_setting.alternate_setting(),
                                            layout.clone(),
                                        ))
                                    }
                                },
                            )
                        }})
                        .collect();

                    if !dfu_interfaces.is_empty() {
                        return Ok(Some(DfuDevice {
                            dev: device,
                            interfaces: dfu_interfaces,
                        }));
                    }
                }
            }
            // If sysfs didn't provide interfaces, fall through to original method
        }
        
        let dfu_interfaces: Vec<DfuInterface> = open_dev
            .configurations()
            .flat_map(|configuration| {
                let open_dev = open_dev.clone();
                let config = configuration.configuration_value();
                configuration.interface_alt_settings().filter_map(
                    move |alt_setting| {
                        if alt_setting.class() != DFU_CLASS
                            || alt_setting.subclass() != DFU_SUBCLASS
                        {
                            None
                        } else {
                            DfuInterface::new(
                                &open_dev,
                                config,
                                alt_setting.interface_number(),
                                alt_setting.alternate_setting(),
                                alt_setting.string_index()?,
                            )
                        }
                    },
                )
            })
            .collect();

        if dfu_interfaces.is_empty() {
            Ok(None)
        } else {
            Ok(Some(DfuDevice {
                dev: device,
                interfaces: dfu_interfaces,
            }))
        }
    }

    pub fn device_info(&self) -> &nusb::DeviceInfo {
        &self.dev
    }

    pub fn id(&self) -> nusb::DeviceId {
        self.dev.id()
    }

    pub fn bus_id(&self) -> &str {
        self.dev.bus_id()
    }

    pub fn device_address(&self) -> u8 {
        self.dev.device_address()
    }

    pub fn vendor_id(&self) -> u16 {
        self.dev.vendor_id()
    }

    pub fn product_id(&self) -> u16 {
        self.dev.product_id()
    }

    pub fn product_string(&self) -> Option<&str> {
        self.dev.product_string()
    }

    pub fn manufacturer_string(&self) -> Option<String> {
        read_device_string_descriptor(&self.dev, |dev_desc| dev_desc.manufacturer_string_index())
    }

    pub fn serial_number(&self) -> Option<&str> {
        self.dev.serial_number()
    }

    pub fn device_version(&self) -> String {
        bcd_version_string(self.dev.device_version())
    }

    /// DFU interfaces and alternate settings combined
    pub fn interfaces(&self) -> &Vec<DfuInterface> {
        &self.interfaces
    }

    pub(crate) fn open(&self) -> Result<nusb::Device, DfuError> {
        Ok(self.dev.open().wait()?)
    }

    pub fn is_dfuse(&self) -> bool {
        self.dfu_descriptor().ok().unwrap_or_default().dfu_version()
            == DFUSE_VERSION_NUMBER
    }

    /// Query the DFU descriptor for this device. If no descriptor can be found,
    /// [DfuDescriptor::default()] is returned.
    pub fn dfu_descriptor(&self) -> Result<DfuDescriptor, DfuError> {
        let open_dev = self.open()?;
        Ok(
            match open_dev.configurations().find_map(|config| {
                config.interface_alt_settings().find_map(|alt_setting| {
                    alt_setting.descriptors().find(is_dfu_descriptor)
                })
            }) {
                Some(dfu_desc) => DfuDescriptor::new(&dfu_desc),
                None => DfuDescriptor::default(),
            },
        )
    }

    /// Find a matching interface and alternate setting
    pub fn find_interface(
        &self,
        start_address: u32,
        end_address: Option<u32>,
    ) -> Result<&DfuInterface, DfuError> {
        self.interfaces
            .iter()
            .find(|intf| {
                let segments = intf.find_segments(start_address, end_address);
                !segments.is_empty()
                // verify boundaries
                && start_address >= segments.first().unwrap().start_addr()
                && end_address.is_none_or(|addr| addr <= segments.last().unwrap().end_addr())
            })
            .ok_or(DfuError::NoMemorySegments)
    }

    /// Return the start address of the first alternate setting
    pub fn get_default_start_address(&self) -> u32 {
        self.interfaces[0].layout().segments[0].start_addr()
    }

    /// Connect to the DFU interface
    ///
    /// Allows for interacting with the DFU interface (ex: read / write firmware).
    pub fn connect(
        &self,
        interface: u8,
        alt_setting: u8,
    ) -> Result<DfuConnection, DfuError> {
        let xfer_size = self.dfu_descriptor()?.transfer_size();
        let dev = self.open()?;
        let intf = dev.claim_interface(interface).wait()?;
        intf.set_alt_setting(alt_setting).wait()?;
        Ok(DfuConnection::new(intf, xfer_size))
    }
}

fn is_dfu_descriptor(desc: &nusb::descriptors::Descriptor) -> bool {
    desc.descriptor_len() == DFU_DESC_LEN
        && desc.descriptor_type() == DFU_DESC_TYPE
}

fn is_dfu_device(dev: &nusb::DeviceInfo) -> bool {
    dev.interfaces()
        .any(|i| i.class() == DFU_CLASS && i.subclass() == DFU_SUBCLASS)
}

pub fn find_dfu_devices(
    vid: Option<u16>,
    pid: Option<u16>,
    sn: Option<&str>,
) -> Result<Vec<DfuDevice>, DfuError> {
    let devices: Vec<nusb::DeviceInfo> = nusb::list_devices()
        .wait()?
        .filter(|dev| {
            vid.is_none_or(|id| dev.vendor_id() == id)
                && pid.is_none_or(|id| dev.product_id() == id)
                && sn.clone().is_none_or(|id| dev.serial_number().unwrap_or("") == id)
        })
        .filter(is_dfu_device)
        .collect();
    let mut dfu_devices = Vec::with_capacity(devices.len());
    for device in devices {
        if let Some(dfu_device) = DfuDevice::from_device_info(device)? {
            dfu_devices.push(dfu_device);
        }
    }
    Ok(dfu_devices)
}

fn bcd_version_string(bcd_version: u16) -> String {
    let major = ((bcd_version >> 12) & 0xF) * 10 + ((bcd_version >> 8) & 0xF);
    let minor = ((bcd_version >> 4) & 0xF) * 10 + (bcd_version & 0xF);
    format!("{}.{:02}", major, minor)
}

fn read_device_string_descriptor(
    dev_info: &nusb::DeviceInfo,
    index_fn: impl Fn(&nusb::descriptors::DeviceDescriptor) -> Option<NonZeroU8>,
) -> Option<String> {
    let device = dev_info.open().wait().ok()?;
    let dev_desc = device.device_descriptor();
    let lang_id = nusb::descriptors::language_id::US_ENGLISH;

    if let Some(idx) = index_fn(&dev_desc) {
        return device
            .get_string_descriptor(idx, lang_id, crate::DEFAULT_TIMEOUT)
            .wait()
            .ok();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bcd_string() {
        assert_eq!(bcd_version_string(0x0200), "2.00");
        assert_eq!(bcd_version_string(0x0211), "2.11");
        assert_eq!(bcd_version_string(0x2200), "22.00");
    }
}
