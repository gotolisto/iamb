package com.gotolisto.iamb.sync

import android.app.Activity
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import com.android.billingclient.api.AcknowledgePurchaseParams
import com.android.billingclient.api.BillingClient
import com.android.billingclient.api.BillingClientStateListener
import com.android.billingclient.api.BillingFlowParams
import com.android.billingclient.api.BillingResult
import com.android.billingclient.api.PendingPurchasesParams
import com.android.billingclient.api.ProductDetails
import com.android.billingclient.api.Purchase
import com.android.billingclient.api.QueryProductDetailsParams
import com.android.billingclient.api.QueryPurchasesParams
import com.gotolisto.iamb.Plan
import com.gotolisto.iamb.Wool

/**
 * Google Play Billing for the plans, in the ":sync" process (like every library: SyncProcessManifest). Talks to the
 * Play Store app on the phone; the plan it finds is kept with [Plan.save] for the main process to read.
 *
 * Every callback comes back on the main thread. Call [end] when done.
 */
internal class PlayBilling(context: Context, private val purchased: (Outcome) -> Unit = {}) {

    /** What came of a purchase. */
    enum class Outcome { ACTIVE, PENDING, CANCELLED, FAILED }

    private val app = context.applicationContext

    /** The purchase tokens of the Merino subscriptions Google Play last said this person holds, for [PlayClaims]. */
    var held: List<String> = emptyList()
        private set
    private val main = Handler(Looper.getMainLooper())

    private val client: BillingClient = BillingClient.newBuilder(app)
        .setListener { result, purchases -> main.post { bought(result, purchases) } }
        .enablePendingPurchases(PendingPurchasesParams.newBuilder().enableOneTimeProducts().build())
        .build()

    /** Connects to Google Play; [ready] says whether it worked. */
    fun connect(ready: (Boolean) -> Unit) {
        if (client.isReady) {
            ready(true)
            return
        }
        client.startConnection(object : BillingClientStateListener {
            override fun onBillingSetupFinished(result: BillingResult) {
                main.post { ready(result.responseCode == BillingClient.BillingResponseCode.OK) }
            }

            override fun onBillingServiceDisconnected() = Unit
        })
    }

    /** Merino as Google Play sells it to this person (prices in their currency, the offers they can have), or null. */
    fun product(done: (ProductDetails?) -> Unit) {
        val params = QueryProductDetailsParams.newBuilder()
            .setProductList(
                listOf(
                    QueryProductDetailsParams.Product.newBuilder()
                        .setProductId(Plan.PRODUCT)
                        .setProductType(BillingClient.ProductType.SUBS)
                        .build(),
                ),
            )
            .build()
        client.queryProductDetailsAsync(params) { result, list ->
            val found = if (result.responseCode == BillingClient.BillingResponseCode.OK) list.firstOrNull() else null
            main.post { done(found) }
        }
    }

    /**
     * Asks Google Play which plan this person has, keeps it ([Plan.save]) and hands it over. Null, and nothing kept,
     * when Play could not answer or does not sell Merino to this app (a test build installed from elsewhere): the
     * phone then stays on the plan it had.
     */
    fun refresh(done: (Wool?) -> Unit) {
        product { merino ->
            if (merino == null) {
                done(null)
                return@product
            }
            val params = QueryPurchasesParams.newBuilder().setProductType(BillingClient.ProductType.SUBS).build()
            client.queryPurchasesAsync(params) { result, purchases ->
                main.post {
                    if (result.responseCode != BillingClient.BillingResponseCode.OK) {
                        done(null)
                        return@post
                    }
                    val active = purchases.filter { Plan.PRODUCT in it.products && it.purchaseState == Purchase.PurchaseState.PURCHASED }
                    val wool = if (active.isEmpty()) Wool.LAMBSWOOL else Wool.MERINO
                    held = active.map { it.purchaseToken }
                    Plan.save(app, wool)
                    acknowledgeAll(active) { done(wool) }
                }
            }
        }
    }

    /** Opens Google Play's purchase sheet for [offer] of [merino]; the result arrives in `purchased`. */
    fun buy(activity: Activity, merino: ProductDetails, offer: ProductDetails.SubscriptionOfferDetails): Boolean {
        val params = BillingFlowParams.newBuilder()
            .setProductDetailsParamsList(
                listOf(
                    BillingFlowParams.ProductDetailsParams.newBuilder()
                        .setProductDetails(merino)
                        .setOfferToken(offer.offerToken)
                        .build(),
                ),
            )
            .build()
        return client.launchBillingFlow(activity, params).responseCode == BillingClient.BillingResponseCode.OK
    }

    fun end() {
        runCatching { client.endConnection() }
    }

    private fun bought(result: BillingResult, purchases: List<Purchase>?) {
        when (result.responseCode) {
            BillingClient.BillingResponseCode.OK -> {
                val mine = purchases.orEmpty().filter { Plan.PRODUCT in it.products }
                when {
                    mine.any { it.purchaseState == Purchase.PurchaseState.PURCHASED } -> {
                        val paid = mine.filter { it.purchaseState == Purchase.PurchaseState.PURCHASED }
                        held = paid.map { it.purchaseToken }
                        acknowledgeAll(paid) {}
                        Plan.save(app, Wool.MERINO)
                        purchased(Outcome.ACTIVE)
                    }
                    mine.any { it.purchaseState == Purchase.PurchaseState.PENDING } -> purchased(Outcome.PENDING)
                    else -> purchased(Outcome.FAILED)
                }
            }
            BillingClient.BillingResponseCode.ITEM_ALREADY_OWNED -> refresh { purchased(if (it == Wool.MERINO) Outcome.ACTIVE else Outcome.FAILED) }
            BillingClient.BillingResponseCode.USER_CANCELED -> purchased(Outcome.CANCELLED)
            else -> {
                Log.w(TAG, "the purchase did not go through: ${result.responseCode} ${result.debugMessage}")
                purchased(Outcome.FAILED)
            }
        }
    }

    /**
     * Acknowledges the purchases not acknowledged yet (Google Play refunds one that is not within 3 days), then calls
     * [then] on the main thread.
     */
    private fun acknowledgeAll(purchases: List<Purchase>, then: () -> Unit) {
        val waiting = purchases.filter { !it.isAcknowledged }
        if (waiting.isEmpty()) {
            then()
            return
        }
        var left = waiting.size
        for (purchase in waiting) {
            val params = AcknowledgePurchaseParams.newBuilder().setPurchaseToken(purchase.purchaseToken).build()
            client.acknowledgePurchase(params) { result ->
                if (result.responseCode != BillingClient.BillingResponseCode.OK) {
                    Log.w(TAG, "a purchase was not acknowledged: ${result.responseCode}; the next check tries again")
                }
                main.post { if (--left == 0) then() }
            }
        }
    }

    companion object {
        private const val TAG = "IambBilling"

        /** The offer to sell for [basePlan]: one with a free trial if this person can have it, else the plain one. */
        fun offer(merino: ProductDetails?, basePlan: String): ProductDetails.SubscriptionOfferDetails? {
            val offers = merino?.subscriptionOfferDetails?.filter { it.basePlanId == basePlan }.orEmpty()
            return offers.firstOrNull { it.offerId != null && trialDays(it) != null } ?: offers.firstOrNull { it.offerId == null }
                ?: offers.firstOrNull()
        }

        /** What the offer costs after any trial, in the person's currency ("$3.99"). */
        fun price(offer: ProductDetails.SubscriptionOfferDetails): String =
            offer.pricingPhases.pricingPhaseList.last().formattedPrice

        fun micros(offer: ProductDetails.SubscriptionOfferDetails): Long =
            offer.pricingPhases.pricingPhaseList.last().priceAmountMicros

        /** The free trial's length in days, or null without one. */
        fun trialDays(offer: ProductDetails.SubscriptionOfferDetails): Int? {
            val free = offer.pricingPhases.pricingPhaseList.firstOrNull { it.priceAmountMicros == 0L } ?: return null
            val m = Regex("""P(?:(\d+)W)?(?:(\d+)D)?""").matchEntire(free.billingPeriod) ?: return null
            val days = (m.groupValues[1].toIntOrNull() ?: 0) * 7 + (m.groupValues[2].toIntOrNull() ?: 0)
            return days.takeIf { it > 0 }
        }
    }
}
