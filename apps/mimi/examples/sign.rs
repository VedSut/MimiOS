//! Подпись пакета обновления. cargo run --example sign -- pub <ключ>  |  sign <ключ> <пакет> <куда>
//! Ключ — 32 случайных байта; лежит вне репозитория. Кто им владеет, может менять систему у всех, кто поставил MimiOS.
use ed25519_compact::{KeyPair, Seed};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seed = Seed::from_slice(&std::fs::read(&a[1]).expect("ключ")).expect("ключ: нужно 32 байта");
    let k = KeyPair::from_seed(seed);
    match a[0].as_str() {
        "pub" => println!("{:?}", &k.pk[..]),
        "sign" => std::fs::write(&a[3], &k.sk.sign(std::fs::read(&a[2]).expect("пакет"), None)[..]).expect("подпись"),
        _ => panic!("pub | sign"),
    }
}
