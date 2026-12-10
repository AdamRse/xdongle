//! MT76 register map and protocol constants.
//!
//! Values from xone (`transport/mt76_defs.h`, `transport/mt76.c`,
//! GPL-2.0-or-later, <https://github.com/dlundqvist/xone>), themselves derived
//! from OpenWrt mt76 (ISC). See `.docs/PROTOCOL.md` §1-§3.

/// Flag added to a register address to access it with the `*_CFG` vendor
/// requests instead of `MULTI_*` (xone `MT_VEND_TYPE_CFG`).
pub const CFG: u32 = 1 << 30;

/// Vendor control requests.
pub mod vend {
    /// Device mode (firmware start / reset).
    pub const DEV_MODE: u8 = 0x01;
    /// Write a MAC/BBP register.
    pub const MULTI_WRITE: u8 = 0x06;
    /// Read a MAC/BBP register.
    pub const MULTI_READ: u8 = 0x07;
    /// Write a CFG register.
    pub const WRITE_CFG: u8 = 0x46;
    /// Read a CFG register.
    pub const READ_CFG: u8 = 0x47;
}

/// `DEV_MODE` value: load the interrupt vector block (start the firmware).
pub const DEV_MODE_LOAD_IVB: u16 = 0x12;
/// `DEV_MODE` value: reset the interrupt vector block (xow
/// `MT_FW_RESET_IVB`, `dongle/mt76.cpp`).
pub const DEV_MODE_RESET_IVB: u16 = 0x01;

// Registers (CFG ones must be accessed with `| CFG`).
pub const CMB_CTRL: u32 = 0x0020;
pub const EFUSE_CTRL: u32 = 0x0024;
pub const EFUSE_DATA_BASE: u32 = 0x0028;
pub const LDO_CTRL_1: u32 = 0x0070;
pub const XO_CTRL5: u32 = 0x0114;
pub const XO_CTRL6: u32 = 0x0118;
/// Power-on RF patch register (CFG), bit 19 must be cleared.
pub const RF_PATCH: u32 = 0x0130;
pub const WPDMA_GLO_CFG: u32 = 0x0208;
pub const WMM_AIFSN: u32 = 0x0214;
pub const WMM_CWMIN: u32 = 0x0218;
pub const WMM_CWMAX: u32 = 0x021c;
pub const FCE_DMA_ADDR: u32 = 0x0230;
pub const FCE_DMA_LEN: u32 = 0x0234;
pub const USB_DMA_CFG: u32 = 0x0238;
pub const TSO_CTRL: u32 = 0x0250;
pub const PBF_SYS_CTRL: u32 = 0x0400;
pub const PBF_CFG: u32 = 0x0404;
pub const PBF_TX_MAX_PCNT: u32 = 0x0408;
pub const RF_BYPASS_0: u32 = 0x0504;
pub const RF_SETTING_0: u32 = 0x050c;
pub const FCE_PSE_CTRL: u32 = 0x0800;
pub const FCE_L2_STUFF: u32 = 0x080c;
pub const TX_CPU_FROM_FCE_BASE_PTR: u32 = 0x09a0;
pub const TX_CPU_FROM_FCE_MAX_COUNT: u32 = 0x09a4;
pub const TX_CPU_FROM_FCE_CPU_DESC_IDX: u32 = 0x09a8;
pub const FCE_PDMA_GLOBAL_CONF: u32 = 0x09c4;
pub const PAUSE_ENABLE_CONTROL1: u32 = 0x0a38;
pub const FCE_SKIP_FS: u32 = 0x0a6c;
pub const MAC_SYS_CTRL: u32 = 0x1004;
pub const MAC_ADDR_DW0: u32 = 0x1008;
pub const MAC_BSSID_DW0: u32 = 0x1010;
pub const MAX_LEN_CFG: u32 = 0x1018;
pub const AMPDU_MAX_LEN_20M1S: u32 = 0x1030;
pub const AMPDU_MAX_LEN_20M2S: u32 = 0x1034;
pub const XIFS_TIME_CFG: u32 = 0x1100;
pub const BKOFF_SLOT_CFG: u32 = 0x1104;
pub const CH_TIME_CFG: u32 = 0x110c;
pub const BEACON_TIME_CFG: u32 = 0x1114;
pub const PWR_PIN_CFG: u32 = 0x1204;
pub const RF_PA_MODE_ADJ0: u32 = 0x1228;
pub const RF_PA_MODE_ADJ1: u32 = 0x122c;
pub const DACCLK_EN_DLY_CFG: u32 = 0x1264;
pub const EDCA_CFG_BASE: u32 = 0x1300;
pub const TX_PIN_CFG: u32 = 0x1328;
pub const TX_SW_CFG0: u32 = 0x1330;
pub const TX_SW_CFG1: u32 = 0x1334;
pub const TXOP_CTRL_CFG: u32 = 0x1340;
pub const TX_RTS_CFG: u32 = 0x1344;
pub const TX_TIMEOUT_CFG: u32 = 0x1348;
pub const TX_RETRY_CFG: u32 = 0x134c;
pub const CCK_PROT_CFG: u32 = 0x1364;
pub const OFDM_PROT_CFG: u32 = 0x1368;
pub const MM20_PROT_CFG: u32 = 0x136c;
pub const GF20_PROT_CFG: u32 = 0x1374;
pub const GF40_PROT_CFG: u32 = 0x1378;
pub const EXP_ACK_TIME: u32 = 0x1380;
pub const TX0_RF_GAIN_CORR: u32 = 0x13a0;
pub const TX1_RF_GAIN_CORR: u32 = 0x13a4;
pub const TX_ALC_CFG_2: u32 = 0x13a8;
pub const TX_ALC_CFG_3: u32 = 0x13ac;
pub const TX_ALC_CFG_0: u32 = 0x13b0;
pub const TX_ALC_CFG_4: u32 = 0x13c0;
pub const TX_PROT_CFG6: u32 = 0x13e0;
pub const TX_PROT_CFG7: u32 = 0x13e4;
pub const TX_PROT_CFG8: u32 = 0x13e8;
pub const PIFS_TX_CFG: u32 = 0x13ec;
pub const RX_FILTR_CFG: u32 = 0x1400;
pub const AUTO_RSP_CFG: u32 = 0x1404;
pub const LEGACY_BASIC_RATE: u32 = 0x1408;
pub const HT_BASIC_RATE: u32 = 0x140c;
pub const EXT_CCA_CFG: u32 = 0x141c;
pub const PN_PAD_MODE: u32 = 0x150c;
pub const TXOP_HLDR_ET: u32 = 0x1608;
pub const BBP_AGC_BASE: u32 = 0x2300;
pub const USB_U3DMA_CFG: u32 = 0x9018;

/// EDCA configuration of access category `n`.
pub const fn edca_cfg_ac(n: u32) -> u32 {
    EDCA_CFG_BASE + (n << 2)
}

/// AGC baseband register `n`.
pub const fn bbp_agc(n: u32) -> u32 {
    BBP_AGC_BASE + (n << 2)
}

// Register fields.
pub const MAC_SYS_CTRL_RESET_CSR: u32 = 1 << 0;
pub const MAC_SYS_CTRL_RESET_BBP: u32 = 1 << 1;
pub const MAC_SYS_CTRL_ENABLE_TX: u32 = 1 << 2;
pub const MAC_SYS_CTRL_ENABLE_RX: u32 = 1 << 3;
pub const USB_DMA_CFG_RX_BULK_EN: u32 = 1 << 22;
pub const USB_DMA_CFG_TX_BULK_EN: u32 = 1 << 23;
pub const EFUSE_CTRL_MODE: u32 = 0b11 << 6;
pub const EFUSE_CTRL_AIN: u32 = 0x3ff << 16;
pub const EFUSE_CTRL_KICK: u32 = 1 << 30;
/// `XO_CTRL5` C2 value field, `GENMASK(14, 8)`.
pub const XO_CTRL5_C2_VAL: u32 = 0x7f << 8;
/// `XO_CTRL6` C2 control field, `GENMASK(14, 8)`.
pub const XO_CTRL6_C2_CTRL: u32 = 0x7f << 8;
pub const BEACON_TIME_CFG_TIMER_EN: u32 = 1 << 16;
/// `SYNC_MODE` field `GENMASK(18, 17)` set to 3 (AP mode), as xone does.
pub const BEACON_TIME_CFG_SYNC_MODE: u32 = 0b11 << 17;
pub const BEACON_TIME_CFG_TBTT_EN: u32 = 1 << 19;
pub const BEACON_TIME_CFG_BEACON_TX: u32 = 1 << 20;

/// `RX_FILTR_CFG` value in promiscuous mode (pairing, channel scan).
pub const RX_FILTER_PROMISCUOUS: u32 = 0x014f13;
/// `RX_FILTR_CFG` value in normal mode.
pub const RX_FILTER_NORMAL: u32 = 0x017f17;

/// Firmware upload: offsets and chunk size.
pub const FW_ILM_OFFSET: u32 = 0x080000;
pub const FW_DLM_OFFSET: u32 = 0x110800;
pub const FW_CHUNK_SIZE: usize = 0x3800;

/// Base added to `BURST_WRITE` addresses (xone `MT_MCU_MEMMAP_WLAN`).
pub const MCU_MEMMAP_WLAN: u32 = 0x410000;

// Chip memory written with `BURST_WRITE`.
pub const WCID_ADDR_BASE: u32 = 0x1800;
pub const WCID_KEY_BASE: u32 = 0x8000;
pub const WCID_IV_BASE: u32 = 0xa000;
pub const WCID_ATTR_BASE: u32 = 0xa800;
pub const SKEY_BASE_0: u32 = 0xac00;
pub const SKEY_MODE_BASE_0: u32 = 0xb000;
pub const SKEY_MODE_BASE_1: u32 = 0xb3f0;
pub const SKEY_BASE_1: u32 = 0xb400;
pub const BEACON_BASE: u32 = 0xc000;

/// Address of the MAC of client `wcid`.
pub const fn wcid_addr(wcid: u32) -> u32 {
    WCID_ADDR_BASE + wcid * 8
}
/// Pairwise key of client `wcid`.
pub const fn wcid_key(wcid: u32) -> u32 {
    WCID_KEY_BASE + wcid * 32
}
/// IV of client `wcid`.
pub const fn wcid_iv(wcid: u32) -> u32 {
    WCID_IV_BASE + wcid * 8
}
/// Attributes of client `wcid`.
pub const fn wcid_attr(wcid: u32) -> u32 {
    WCID_ATTR_BASE + wcid * 4
}

/// WCID table entries (0 unused, clients 1..16).
pub const NUM_WCID: u32 = 17;

/// EFUSE fields.
pub mod efuse {
    pub const CHIP_ID: u16 = 0x0000;
    pub const MAC_ADDR: u16 = 0x0004;
    pub const XTAL_TRIM_1: u16 = 0x003a;
    pub const TX_POWER_0_START_2G: u16 = 0x0056;
    pub const TX_POWER_0_START_5G: u16 = 0x0062;
    pub const TX_POWER_GROUP_SIZE_5G: u16 = 5;
    pub const XTAL_TRIM_2: u16 = 0x009e;
}

/// MCU commands (`CMD` field of the message info).
pub mod cmd {
    /// Raw packet / firmware chunk (no command).
    pub const PACKET_TX: u8 = 0;
    pub const FUN_SET_OP: u8 = 1;
    pub const LOAD_CR: u8 = 2;
    /// Used by Microsoft's firmware for its own commands ("ms commands").
    pub const INIT_GAIN_OP: u8 = 3;
    pub const BURST_WRITE: u8 = 8;
    pub const LED_MODE_OP: u8 = 16;
    pub const POWER_SAVING_OP: u8 = 20;
    pub const WOW_FEATURE: u8 = 24;
    pub const SWITCH_CHANNEL_OP: u8 = 30;
    pub const CALIBRATION_OP: u8 = 31;
}

/// Commands of Microsoft's firmware (payload of `INIT_GAIN_OP`).
pub mod ms {
    pub const SET_MAC_ADDRESS: u32 = 0x00;
    pub const ADD_CLIENT: u32 = 0x01;
    pub const REMOVE_CLIENT: u32 = 0x02;
    pub const SET_IDLE_TIME: u32 = 0x05;
    pub const SET_CHAN_CANDIDATES: u32 = 0x07;
}

/// `FUN_SET_OP` functions.
pub const FUNC_Q_SELECT: u32 = 1;
/// `LOAD_CR` mode: RF + BBP.
pub const CR_MODE_RF_BBP: u8 = 2;
/// `POWER_SAVING_OP` modes.
pub const RADIO_OFF: u32 = 0x30;
pub const RADIO_ON: u32 = 0x31;
/// `CALIBRATION_OP` calibrations.
pub const CAL_TEMP_SENSOR: u32 = 2;
pub const CAL_RXDCOC: u32 = 3;
pub const CAL_RC: u32 = 4;
/// `WOW_FEATURE` features and traffic targets.
pub const WOW_ENABLE: u32 = 0x01;
pub const WOW_TRAFFIC: u32 = 0x03;
pub const WOW_TO_FIRMWARE: u8 = 0x00;

/// Register writes done at radio init, in order (xone
/// `xone_mt76_init_registers`, `transport/mt76.c`, GPL-2.0-or-later).
pub const INIT_REGISTERS: &[(u32, u32)] = &[
    (
        MAC_SYS_CTRL,
        MAC_SYS_CTRL_RESET_BBP | MAC_SYS_CTRL_RESET_CSR,
    ),
    (USB_DMA_CFG, 0),
    (MAC_SYS_CTRL, 0),
    (PWR_PIN_CFG, 0),
    (LDO_CTRL_1, 0x6b006464),
    (WPDMA_GLO_CFG, 0x70),
    (WMM_AIFSN, 0x2273),
    (WMM_CWMIN, 0x2344),
    (WMM_CWMAX, 0x34aa),
    (FCE_DMA_ADDR, 0x041200),
    (TSO_CTRL, 0),
    (PBF_SYS_CTRL, 0x080c00),
    (PBF_TX_MAX_PCNT, 0x1fbf1f1f),
    (FCE_PSE_CTRL, 0x01),
    (
        MAC_SYS_CTRL,
        MAC_SYS_CTRL_ENABLE_RX | MAC_SYS_CTRL_ENABLE_TX,
    ),
    (AUTO_RSP_CFG, 0x13),
    (MAX_LEN_CFG, 0x3e3fff),
    (AMPDU_MAX_LEN_20M1S, 0xfffc9855),
    (AMPDU_MAX_LEN_20M2S, 0xff),
    (BKOFF_SLOT_CFG, 0x0109),
    (PWR_PIN_CFG, 0),
    (edca_cfg_ac(0), 0x064320),
    (edca_cfg_ac(1), 0x0a4700),
    (edca_cfg_ac(2), 0x043238),
    (edca_cfg_ac(3), 0x03212f),
    (TX_PIN_CFG, 0x150f0f),
    (TX_SW_CFG0, 0x101001),
    (TX_SW_CFG1, 0x010000),
    (TXOP_CTRL_CFG, 0x10583f),
    (TX_TIMEOUT_CFG, 0x0a0f90),
    (TX_RETRY_CFG, 0x47d01f0f),
    (CCK_PROT_CFG, 0x03f40003),
    (OFDM_PROT_CFG, 0x03f40003),
    (MM20_PROT_CFG, 0x01742004),
    (GF20_PROT_CFG, 0x01742004),
    (GF40_PROT_CFG, 0x03f42084),
    (EXP_ACK_TIME, 0x2c00dc),
    (TX_ALC_CFG_2, 0x22160a00),
    (TX_ALC_CFG_3, 0x22160a76),
    (TX_ALC_CFG_0, 0x3f3f1818),
    (TX_ALC_CFG_4, 0x0606),
    (PIFS_TX_CFG, 0x060fff),
    (RX_FILTR_CFG, RX_FILTER_NORMAL),
    (LEGACY_BASIC_RATE, 0x017f),
    (HT_BASIC_RATE, 0x8003),
    (PN_PAD_MODE, 0x02),
    (TXOP_HLDR_ET, 0x02),
    (TX_PROT_CFG6, 0xe3f42004),
    (TX_PROT_CFG7, 0xe3f42084),
    (TX_PROT_CFG8, 0xe3f42104),
    (DACCLK_EN_DLY_CFG, 0),
    (RF_PA_MODE_ADJ0, 0xee000000),
    (RF_PA_MODE_ADJ1, 0xee000000),
    (TX0_RF_GAIN_CORR, 0x0f3c3c3c),
    (TX1_RF_GAIN_CORR, 0x0f3c3c3c),
    (PBF_CFG, 0x1efebcf5),
    (PAUSE_ENABLE_CONTROL1, 0x0a),
    (RF_BYPASS_0, 0x7f000000),
    (RF_SETTING_0, 0x1a800000),
    (XIFS_TIME_CFG, 0x33a40e0a),
    (FCE_L2_STUFF, 0x03ff0223),
    (TX_RTS_CFG, 0),
    (BEACON_TIME_CFG, 0x0640),
    (EXT_CCA_CFG, 0xf0e4),
    (CH_TIME_CFG, 0x015f),
];
