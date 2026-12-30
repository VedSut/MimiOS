package app.mimios.phone.net

import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * Общая с компьютером часть протокола: apps/link через rust/src/lib.rs. null и -1 — данные чужие, сбой — IOException.
 * Шифр, ключи и сеть остаются здесь, в Java. Имена знает Rust: переименовать — поправить и там, и в proguard-rules.pro
 */
internal object Core {
    init { System.loadLibrary("mimi_phone") }

    external fun helloHead(pairing: Boolean, id: ByteArray, nonce: ByteArray, open: ByteArray): ByteArray
    external fun helloMac(k: Sealer, head: ByteArray): ByteArray
    external fun derive(k: Sealer, hello: ByteArray, ns: ByteArray, es: ByteArray, x: ByteArray): ByteArray
    external fun pairKey(secret: ByteArray): ByteArray
    external fun room(k: Sealer): ByteArray
    external fun frame(text: Int): ByteArray?
    external fun size(len: ByteArray): Int
    external fun iv(n: Long): ByteArray
    external fun ask(k: Sealer, nonce: ByteArray): ByteArray
    external fun here(k: Sealer, nonce: ByteArray, b: ByteArray): Int
    external fun ticket(text: ByteArray): ByteArray?
    external fun allowData(ask: ByteArray, v: ByteArray, face: ByteArray): ByteArray
    external fun cmdData(ask: ByteArray, text: ByteArray): ByteArray
    external fun rawSign(der: ByteArray): ByteArray?

    // отсюда берёт хеши Rust
    fun sha256(b: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").digest(b)
    fun hmac(k: ByteArray, b: ByteArray): ByteArray = Mac.getInstance("HmacSHA256").run { init(SecretKeySpec(k, "HmacSHA256")); doFinal(b) }
}
