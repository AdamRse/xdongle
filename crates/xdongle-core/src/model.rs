//! Known Xbox One wireless dongle models.
//!
//! Product ids and firmware file names come from xone
//! (`transport/dongle.c`, `install/firmware.sh`, GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>).

/// USB vendor id of every supported dongle (Microsoft).
pub const VENDOR_ID: u16 = 0x045e;

/// Static description of a dongle model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DongleModel {
    /// USB product id.
    pub product_id: u16,
    /// Human readable name.
    pub name: &'static str,
    /// Name of the firmware file inside the Microsoft cab archive.
    pub cab_firmware: &'static str,
    /// Build time stored in the header of the firmware published for this
    /// model (checked offline on the Windows Update files, step 10).
    pub firmware_build: &'static str,
    /// Whether the model has been validated on real hardware.
    pub tested: bool,
}

impl DongleModel {
    /// File name of the installed firmware (`xdongle_<pid>.bin`), as written
    /// by `scripts/fetch-firmware.sh`.
    pub fn firmware_file_name(&self) -> String {
        format!("xdongle_{:04x}.bin", self.product_id)
    }
}

/// Every supported dongle model.
pub const MODELS: [DongleModel; 4] = [
    DongleModel {
        product_id: 0x02e6,
        name: "Xbox Wireless Adapter for Windows (2015)",
        cab_firmware: "FW_ACC_00U.bin",
        firmware_build: "201509162123____",
        tested: true,
    },
    DongleModel {
        product_id: 0x02fe,
        name: "Xbox Wireless Adapter for Windows (2017, slim)",
        cab_firmware: "FW_ACC_00U.bin",
        firmware_build: "201703281033____",
        tested: false,
    },
    DongleModel {
        product_id: 0x02f9,
        name: "Xbox Wireless Adapter (built-in)",
        cab_firmware: "FW_ACC_CL.bin",
        firmware_build: "201703171751____",
        tested: false,
    },
    DongleModel {
        product_id: 0x091e,
        name: "Xbox Wireless Adapter (Surface Book 2)",
        cab_firmware: "FW_ACC_BR.bin",
        firmware_build: "201604261926____",
        tested: false,
    },
];

/// Look up a model by USB vendor and product id.
pub fn find_model(vendor_id: u16, product_id: u16) -> Option<&'static DongleModel> {
    if vendor_id != VENDOR_ID {
        return None;
    }
    MODELS.iter().find(|m| m.product_id == product_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_known_models() {
        let m = find_model(0x045e, 0x02e6).unwrap();
        assert_eq!(m.cab_firmware, "FW_ACC_00U.bin");
        assert!(m.tested);
        assert_eq!(
            find_model(0x045e, 0x091e).unwrap().cab_firmware,
            "FW_ACC_BR.bin"
        );
    }

    #[test]
    fn rejects_unknown_ids() {
        assert!(find_model(0x045e, 0x07b6).is_none());
        assert!(find_model(0x1234, 0x02e6).is_none());
    }

    #[test]
    fn firmware_file_name_matches_script() {
        assert_eq!(MODELS[0].firmware_file_name(), "xdongle_02e6.bin");
        assert_eq!(MODELS[3].firmware_file_name(), "xdongle_091e.bin");
    }

    #[test]
    fn product_ids_are_unique() {
        for (i, a) in MODELS.iter().enumerate() {
            for b in &MODELS[i + 1..] {
                assert_ne!(a.product_id, b.product_id);
            }
        }
    }
}
