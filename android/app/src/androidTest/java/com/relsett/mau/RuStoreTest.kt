package com.relsett.mau

import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import ru.rustore.sdk.pay.model.RuStorePaymentException

/**
 * RuStore's Pay SDK as the app starts it (by hand, its provider removed): it starts, and a build
 * not signed with the release key is offered nothing (RuStore takes payments only from an APK
 * signed like the one in its console). A real payment needs the release build: not here.
 */
@RunWith(AndroidJUnit4::class)
class RuStoreTest {
    @Test fun aDebugBuildIsOfferedNothing() = runBlocking {
        val store = RuStore(InstrumentationRegistry.getInstrumentation().targetContext)
        val price = try {
            withTimeout(60_000) { store.price() }
        } catch (e: Exception) {
            Log.i("RuStoreTest", "price: $e")
            // Not started, or started without our app's id: the app's own setup is wrong.
            assertFalse("$e", e is RuStorePaymentException.RuStorePayClientNotCreated || e is RuStorePaymentException.RuStorePayInvalidConsoleAppId)
            null
        }
        Log.i("RuStoreTest", "price: $price")
        // Why, for the log: RuStore's own word on this build.
        val why = runCatching { ru.rustore.sdk.pay.RuStorePayClient.instance.getPurchaseInteractor().getPurchaseAvailability().await() }
        Log.i("RuStoreTest", "availability: ${why.getOrNull()?.let { (it as? ru.rustore.sdk.pay.model.PurchaseAvailabilityResult.Unavailable)?.cause ?: it } ?: why.exceptionOrNull()}")
        if (BuildConfig.DEBUG) assertNull(price)
    }
}
