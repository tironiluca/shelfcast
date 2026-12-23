use serde::Serialize;

/// Why a row was rejected. The code is for the UI, which translates it; the text is for the log,
/// the command line and whoever calls the API.
#[derive(Debug, Clone, PartialEq, Serialize, thiserror::Error)]
#[serde(tag = "code", content = "value", rename_all = "snake_case")]
pub enum Problem {
    #[error("there is no barcode")]
    BarcodeMissing,
    #[error("'{0}' is not a barcode: it has 8, 12, 13 or 14 digits")]
    BarcodeInvalid(String),
    #[error("'{0}' has a wrong check digit")]
    BarcodeCheckDigit(String),
    #[error("the barcode is there twice")]
    BarcodeTwice,
    #[error("the price is empty or zero")]
    PriceMissing,
    #[error("'{0}' is not a price")]
    PriceInvalid(String),
    #[error("'{0}' can be read in two ways: say which is the decimal separator")]
    PriceAmbiguous(String),
    #[error("{0} has fractions of a cent")]
    PriceFraction(String),
    #[error("the sale price is higher than the list price")]
    SaleTooHigh,
    #[error("the price is net but there is no VAT rate")]
    VatMissing,
    #[error("there is no store with code '{0}'")]
    StoreUnknown(String),
}
