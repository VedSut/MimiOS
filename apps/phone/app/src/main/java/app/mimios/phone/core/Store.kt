package app.mimios.phone.core

import android.app.KeyguardManager
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.KeyProtection
import app.mimios.phone.net.Sealer
import app.mimios.phone.net.b64
import app.mimios.phone.net.pack
import app.mimios.phone.net.unb64
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import javax.crypto.Mac
import javax.crypto.SecretKey
import javax.crypto.spec.SecretKeySpec

/** подключённый компьютер. Самого ключа здесь нет, только его имя в хранилище Android */
class Saved(val id: ByteArray, val name: String, val host: String, val port: Int, val alias: String)

/** настройки приложения */
class Store(ctx: Context) {
    private val p = ctx.getSharedPreferences("mimi", Context.MODE_PRIVATE)

    var pc: Saved?
        get() {
            val id = p.getString("id", null)?.let(::unb64) ?: return null
            return Saved(id, p.getString("name", "") ?: "", p.getString("host", "") ?: "", p.getInt("port", 0), p.getString("alias", "") ?: "")
        }
        // commit, а не apply: ключ уже в хранилище, и запись о нём не должна потеряться
        set(v) { p.edit().apply { if (v == null) for (k in listOf("id", "name", "host", "port", "alias", "far")) remove(k) else { remove("far");  putString("id", b64(v.id)); putString("name", v.name); putString("host", v.host); putInt("port", v.port); putString("alias", v.alias) } }.commit() }

    fun moved(host: String, port: Int) = p.edit().putString("host", host).putInt("port", port).apply()
    fun renamed(name: String) = p.edit().putString("name", name).apply()

    /** на компьютере разрешена связь вне дома: только тогда телефон обращается к посреднику */
    var far: Boolean get() = p.getBoolean("far", false); set(v) = p.edit().putBoolean("far", v).apply()
    /** показывать ли уведомления этого вида; вид — канал из Notes */
    fun wants(kind: String) = p.getBoolean("note.$kind", true)
    fun want(kind: String, on: Boolean) = p.edit().putBoolean("note.$kind", on).apply()
    var events: String get() = p.getString("events", "[]") ?: "[]"; set(v) = p.edit().putString("events", v).apply()
    var checked: Long get() = p.getLong("checked", 0); set(v) = p.edit().putLong("checked", v).apply()
    var fresh: String get() = p.getString("fresh", "") ?: ""; set(v) = p.edit().putString("fresh", v).apply()
}

/** ключи в хранилище Android: достать их оттуда нельзя даже этому приложению */
object Vault {
    private val ks: KeyStore by lazy { KeyStore.getInstance("AndroidKeyStore").apply { load(null) } }

    fun put(alias: String, key: ByteArray) = ks.setEntry(alias, KeyStore.SecretKeyEntry(SecretKeySpec(key, "HmacSHA256")), KeyProtection.Builder(KeyProperties.PURPOSE_SIGN).build())
    fun sealer(alias: String): Sealer? {
        val k = runCatching { ks.getKey(alias, null) as? SecretKey }.getOrNull() ?: return null
        return Sealer { parts -> Mac.getInstance("HmacSHA256").run { init(k); parts.forEach { update(it) }; doFinal() } }
    }

    /** Ключ для «Разрешить»: каждую подпись Android выдаёт только после отпечатка, лица или PIN. null — блокировки экрана нет */
    fun newSign(ctx: Context, alias: String): ByteArray? {
        if (!ctx.getSystemService(KeyguardManager::class.java).isDeviceSecure) return null
        return runCatching {
            KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").run {
                initialize(KeyGenParameterSpec.Builder(alias + SIGN, KeyProperties.PURPOSE_SIGN).setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1")).setDigests(KeyProperties.DIGEST_SHA256)
                    .setUserAuthenticationRequired(true).setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL).build())
                pack((generateKeyPair().public as ECPublicKey).w)
            }
        }.getOrNull()
    }
    fun signature(alias: String): Signature? = runCatching { Signature.getInstance("SHA256withECDSA").apply { initSign(ks.getKey(alias + SIGN, null) as PrivateKey) } }.getOrNull()
    fun drop(alias: String) { for (a in listOf(alias, alias + SIGN)) runCatching { ks.deleteEntry(a) } }
    private const val SIGN = ".allow"
}
