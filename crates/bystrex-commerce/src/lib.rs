//! The "Shop" module's talk with the outside: payment providers and 54-FZ
//! receipts. No database here: the caller passes the order and stores the answer.

pub mod cdek;
pub mod payment;
pub mod receipt;
pub mod yookassa;

pub use payment::{NewPayment, Payment, PaymentError, PaymentProvider, PaymentStatus};
pub use receipt::{Customer, Receipt, ReceiptItem};
