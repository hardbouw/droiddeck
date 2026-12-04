package za.co.hbit.droiddeck.link

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.math.BigInteger
import java.net.Socket
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.Principal
import java.security.PrivateKey
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.security.spec.ECGenParameterSpec
import java.util.Date
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLEngine
import javax.net.ssl.X509ExtendedKeyManager
import javax.net.ssl.X509TrustManager
import javax.security.auth.x500.X500Principal

/**
 * The phone's TLS identity: an EC P-256 key in the Android Keystore with a
 * self-signed certificate. Desktops pin its SHA-256 at pairing; the phone pins
 * each desktop's certificate the same way.
 */
object Identity {
    private const val ALIAS = "droiddeck-link"

    private val keyStore: KeyStore by lazy { KeyStore.getInstance("AndroidKeyStore").apply { load(null) } }

    /** Set by DroidDeckApp: holds the stored fingerprint and the paired desktops (A1). */
    @Volatile var store: Store? = null

    /** The key can't be read while desktops are paired; nothing new is made (A1). */
    @Volatile var keyMissing = false
        private set

    class KeyMissingException : java.security.GeneralSecurityException("the phone's link key can't be read")

    @Volatile private var checked = false

    /**
     * Make the key on first run only. Android's `containsAlias` also answers
     * false on a Keystore hiccup, so a missing key is asked about three times,
     * and while desktops are paired a new key is never made silently: that
     * would make every pairing stale with no trace (A1).
     */
    @Synchronized
    fun ensure() {
        if (checked) return
        val st = store
        if (!hasKey()) {
            if (st != null && st.desktops().isNotEmpty()) {
                keyMissing = true
                throw KeyMissingException()
            }
            generate()
        }
        keyMissing = false
        val fp = sha256Hex((keyStore.getCertificate(ALIAS) as X509Certificate).encoded)
        if (st != null) {
            val stored = st.keyFingerprint
            if (stored != null && !stored.equals(fp, ignoreCase = true)) st.keyChanged = true
            if (stored == null || !stored.equals(fp, ignoreCase = true)) st.keyFingerprint = fp
        }
        checked = true
    }

    private fun hasKey(): Boolean {
        var error: Exception? = null
        repeat(3) { attempt ->
            try {
                if (keyStore.containsAlias(ALIAS)) return true
                error = null
            } catch (e: Exception) {
                error = e
            }
            if (attempt < 2) Thread.sleep(300)
        }
        // Three errors in a row: don't take that as "no key".
        error?.let { throw it }
        return false
    }

    private fun generate() {
        val now = System.currentTimeMillis()
        val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_SHA384, KeyProperties.DIGEST_SHA512)
            .setCertificateSubject(X500Principal("CN=DroidDeck phone, O=DroidDeck"))
            .setCertificateSerialNumber(BigInteger.valueOf(now))
            .setCertificateNotBefore(Date(now - 24L * 3600 * 1000))
            .setCertificateNotAfter(Date(now + 30L * 365 * 24 * 3600 * 1000))
            .setUserAuthenticationRequired(false)
            .build()
        KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").apply {
            initialize(spec)
            generateKeyPair()
        }
    }

    val certificate: X509Certificate
        get() {
            ensure()
            return keyStore.getCertificate(ALIAS) as X509Certificate
        }

    private val privateKey: PrivateKey
        get() {
            ensure()
            return keyStore.getKey(ALIAS, null) as PrivateKey
        }

    val fingerprint: String get() = sha256Hex(certificate.encoded)

    fun shortFingerprint(fp: String): String = fp.chunked(2).take(8).joinToString(":") { it.uppercase() }

    fun sha256Hex(b: ByteArray): String = MessageDigest.getInstance("SHA-256").digest(b).joinToString("") { "%02x".format(it) }

    private val keyManager = object : X509ExtendedKeyManager() {
        override fun getClientAliases(keyType: String?, issuers: Array<out Principal>?) = arrayOf(ALIAS)
        override fun chooseClientAlias(keyType: Array<out String>?, issuers: Array<out Principal>?, socket: Socket?) = ALIAS
        override fun getServerAliases(keyType: String?, issuers: Array<out Principal>?) = arrayOf(ALIAS)
        override fun chooseServerAlias(keyType: String?, issuers: Array<out Principal>?, socket: Socket?) = ALIAS
        override fun chooseEngineClientAlias(keyType: Array<out String>?, issuers: Array<out Principal>?, engine: SSLEngine?) = ALIAS
        override fun chooseEngineServerAlias(keyType: String?, issuers: Array<out Principal>?, engine: SSLEngine?) = ALIAS
        override fun getCertificateChain(alias: String?) = arrayOf(certificate)
        override fun getPrivateKey(alias: String?) = privateKey
    }

    /** Trust exactly the certificates whose SHA-256 `trusted` accepts. */
    private fun pinning(trusted: (String) -> Boolean) = object : X509TrustManager {
        private fun check(chain: Array<out X509Certificate>?) {
            val leaf = chain?.firstOrNull() ?: throw CertificateException("no certificate")
            val fp = sha256Hex(leaf.encoded)
            if (!trusted(fp)) throw CertificateException("certificate ${shortFingerprint(fp)} is not paired")
        }
        override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) = check(chain)
        override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) = check(chain)
        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }

    fun context(trusted: (String) -> Boolean): SSLContext =
        SSLContext.getInstance("TLS").apply { init(arrayOf(keyManager), arrayOf(pinning(trusted)), null) }

    val protocols = arrayOf("TLSv1.3")
}
