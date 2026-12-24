#![no_std]
#![no_main]
mod common;
#[panic_handler]
fn on_panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
pub unsafe fn port_out(port: u16, v: u8) {
    core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack, preserves_flags))
}
pub unsafe fn read_byte(a: u64) -> u8 {
    (a as *const u8).read_volatile()
}
#[no_mangle]
pub extern "efiapi" fn efi_main(h: common::P, st: common::P) -> usize {
    unsafe { common::run(h, st) }
}
