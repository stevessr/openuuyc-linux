package org.openuuyc.pico.uu

/** Startup validation policy, independently testable without Android Keystore/network. */
internal class UuSavedLoginFlow(
    private val vault: UuSessionVault,
    private val validate: (UuAccount) -> Unit
) {
    enum class Result { NONE, RESTORED, REVOKED, RETRY }
    fun restore(retries: Int = 0, isCurrent: () -> Boolean = { true }, pause: () -> Unit = { Thread.sleep(1000) },
                prepare: () -> Unit = {}): Result {
        val saved = try { vault.load() } catch (_: Exception) { return Result.RETRY }
            ?: return Result.NONE
        var prepared = false
        repeat(retries + 1) { attempt ->
            if (!isCurrent() || Thread.currentThread().isInterrupted) return Result.RETRY
            try {
                if (!prepared) {
                    prepare()
                    prepared = true
                }
                if (!isCurrent()) return Result.RETRY
                validate(saved)
                return if (isCurrent()) Result.RESTORED else Result.RETRY
            } catch (error: Exception) {
                if (!isCurrent()) return Result.RETRY
                if (prepared && error is UuNrdResponseException &&
                    (error.httpStatus == 401 || error.businessCode in setOf(1001, 1002, 1120))) {
                    // Only explicit credential rejection clears the encrypted record.
                    return try { vault.clear(); Result.REVOKED } catch (_: Exception) { Result.RETRY }
                }
                val transient = when (error) {
                    is UuNrdResponseException -> error.businessCode != 1006 && (error.httpStatus >= 500 || error.httpStatus == 429 || error.httpStatus in 200..299)
                    else -> error is java.io.IOException
                }
                if (!transient || attempt == retries) return Result.RETRY
                try { pause() } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    return Result.RETRY
                }
            }
        }
        return Result.RETRY
    }
}
