package com.relsett.mau

import android.content.Context
import android.content.Intent
import com.relsett.mau.core.RuStorePurchase
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import ru.rustore.sdk.pay.RuStorePayClient
import ru.rustore.sdk.pay.RuStorePayClientProvider
import ru.rustore.sdk.pay.model.ConsoleApplicationId
import ru.rustore.sdk.pay.model.PreferredPurchaseType
import ru.rustore.sdk.pay.model.ProductId
import ru.rustore.sdk.pay.model.ProductPurchase
import ru.rustore.sdk.pay.model.ProductPurchaseParams
import ru.rustore.sdk.pay.model.ProductPurchaseStatus
import ru.rustore.sdk.pay.model.ProductType
import ru.rustore.sdk.pay.model.PurchaseAvailabilityResult
import ru.rustore.sdk.pay.model.RuStorePaymentException
import ru.rustore.sdk.pay.model.SdkTheme

/**
 * Where the relay license is bought (ios/App/RelayLicense.swift's StoreKit part): RuStore on a
 * phone, a fake in the tests. What the store says is for the screens; whether the relay lets the
 * phone in is the server's to say, once it has checked the purchase with RuStore (push/rustore.go).
 */
interface LicenseStore {
    /** The price to show, when this phone can buy here; null when it cannot. */
    suspend fun price(): String?

    /** Buys the license; null when the person closed the payment. */
    suspend fun buy(dark: Boolean): RuStorePurchase?

    /** The purchase made before (on this phone, or with the RuStore account), or null. */
    suspend fun restore(): RuStorePurchase?
}

/** A purchase kept on the phone, as one line ("invoice\tpurchase\t0|1"). */
object KeptPurchase {
    fun encode(p: RuStorePurchase): String = listOf(p.invoice, p.purchase, if (p.sandbox) "1" else "0").joinToString("\t")

    fun decode(s: String): RuStorePurchase? {
        val parts = s.split('\t')
        if (parts.size != 3 || parts[0].isEmpty() || parts[1].isEmpty()) return null
        return RuStorePurchase(parts[0], parts[1], parts[2] == "1")
    }
}

/** MAU_DEMO_PRICE: a store that sells at that price at once and has nothing to restore (UI tests). */
class DemoStore(private val shown: String) : LicenseStore {
    override suspend fun price() = shown
    override suspend fun buy(dark: Boolean) = RuStorePurchase("1", "00000000-0000-0000-0000-000000000000", true)
    override suspend fun restore(): RuStorePurchase? = null
}

/**
 * RuStore's Pay SDK. It pays by card, SBP or SberPay with or without the RuStore app on the
 * phone, as long as the APK carries the signature of the one in RuStore Console: an APK from
 * GitHub signed with the same release key works, a debug build does not (RuStore refuses it, and
 * then nothing is offered).
 *
 * The SDK starts only when it is needed (Settings → Relays with our relay, or a bank app sending
 * the person back to a payment), not at every launch: its own provider is removed from the
 * manifest, so nothing goes to RuStore from a phone that never looks at the purchase.
 */
class RuStore(context: Context) : LicenseStore {
    private val app = context.applicationContext

    override suspend fun price(): String? = io {
        val c = client(app)
        val available = c.getPurchaseInteractor().getPurchaseAvailability().await()
        if (available !is PurchaseAvailabilityResult.Available) {
            Trace.event("rustore unavailable: ${(available as? PurchaseAvailabilityResult.Unavailable)?.cause?.javaClass?.simpleName}")
            return@io null
        }
        c.getProductInteractor().getProducts(listOf(ProductId(PRODUCT))).await()
            .firstOrNull { it.productId.value == PRODUCT }?.amountLabel?.value
    }

    override suspend fun buy(dark: Boolean): RuStorePurchase? = io {
        val params = ProductPurchaseParams(ProductId(PRODUCT), null, null, null, null, null)
        try {
            val r = client(app).getPurchaseInteractor().purchase(params, PreferredPurchaseType.ONE_STEP, theme(dark), null).await()
            RuStorePurchase(r.invoiceId.value, r.purchaseId.value, r.sandbox)
        } catch (e: RuStorePaymentException.ProductPurchaseCancelled) {
            null
        } catch (e: Exception) {
            // Bought before (RuStore says so and takes nothing): that purchase, if it is found.
            findBought() ?: throw e
        }
    }

    override suspend fun restore(): RuStorePurchase? = io { findBought() }

    private fun findBought(): RuStorePurchase? =
        client(app).getPurchaseInteractor().getPurchases(ProductType.NON_CONSUMABLE_PRODUCT, ProductPurchaseStatus.CONFIRMED, null).await()
            .filterIsInstance<ProductPurchase>()
            .firstOrNull { it.productId.value == PRODUCT && it.status == ProductPurchaseStatus.CONFIRMED }
            ?.let { RuStorePurchase(it.invoiceId.value, it.purchaseId.value, it.sandbox) }

    /** The SDK's tasks block until done: off the main thread. */
    private suspend fun <T> io(block: () -> T): T = withContext(Dispatchers.IO) { block() }

    companion object {
        /** Mau in RuStore Console (the number in its address). */
        const val APP_ID = "2063810853"
        /** The link a bank app returns to the payment with (the manifest's intent filter). */
        const val SCHEME = "mau-pay"
        const val PRODUCT = "com.relsett.mau.relay"

        @Volatile private var started: RuStorePayClient? = null

        @Synchronized
        private fun client(context: Context): RuStorePayClient = started ?: try {
            RuStorePayClientProvider().provide(context.applicationContext, ConsoleApplicationId(APP_ID), mapOf("scheme" to SCHEME))
        } catch (e: RuStorePaymentException.RuStorePayClientAlreadyExist) {
            RuStorePayClient.instance
        }.also { started = it }

        private fun theme(dark: Boolean) = if (dark) SdkTheme.DARK else SdkTheme.LIGHT

        /**
         * A bank app sent the person back to the payment: its link goes to the SDK. Only when the
         * SDK was started for a purchase: the link is open to any app or page, and must not start
         * it.
         */
        fun proceed(intent: Intent?, dark: Boolean) {
            if (intent?.data?.scheme != SCHEME) return
            val client = started ?: return
            runCatching { client.getIntentInteractor().proceedIntent(intent, theme(dark)) }
                .onFailure { Trace.event("rustore intent: ${it.javaClass.simpleName}") }
        }
    }
}
