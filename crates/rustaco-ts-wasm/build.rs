fn main() {
    // The checker recurses as deeply as the types it reads; the default stack is 1 MiB.
    println!("cargo::rustc-link-arg=-zstack-size=8388608");
}
