package za.co.hbit.droiddeck.agent

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Environment
import android.provider.MediaStore
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * CSV sheets the agent fills while it reads slips and invoices, saved in Downloads/DroidDeck so the
 * owner can open them in Excel. Each agent run starts its own files; a sheet's file is created on
 * its first row, so a run that finds no fuel slips leaves no empty fuel file.
 */
object SheetStore {
    class Sheet(val key: String, val title: String, val columns: List<Pair<String, String>>)

    val INVOICES = Sheet("invoices", "invoices", listOf(
        "date" to "Date", "poster" to "Poster", "vendor" to "Vendor", "invoice_no" to "Invoice no",
        "item" to "Item", "qty" to "Qty", "price" to "Price", "total" to "Total", "vat" to "VAT",
    ))
    val FUEL = Sheet("fuel", "fuel", listOf(
        "date" to "Date", "price_per_litre" to "Price per litre", "total_cost" to "Total fill cost",
        "litres" to "Litres", "odometer" to "Odometer", "registration" to "Registration",
    ))

    private class Open(val uri: Uri, val name: String, var rows: Int)
    private val open = mutableMapOf<String, Open>()
    private var stamp = ""

    /** A new run: the next rows go to new files. */
    @Synchronized fun begin() {
        open.clear()
        stamp = SimpleDateFormat("yyyy-MM-dd HHmm", Locale.US).format(Date())
    }

    /** Appends rows; returns the file name and how many rows it now holds. */
    @Synchronized fun add(ctx: Context, sheet: Sheet, rows: List<Map<String, Any?>>): Pair<String, Int> {
        if (rows.isEmpty()) throw AgentError("rows is empty.")
        val file = open[sheet.key] ?: create(ctx, sheet).also { open[sheet.key] = it }
        val text = buildString { rows.forEach { row -> appendLine(sheet.columns.joinToString(",") { (k, _) -> cell(row[k]) }) } }
        val out = ctx.contentResolver.openOutputStream(file.uri, "wa") ?: throw AgentError("Could not write ${file.name}.")
        out.use { it.write(text.toByteArray(Charsets.UTF_8)) }
        file.rows += rows.size
        return file.name to file.rows
    }

    private fun create(ctx: Context, sheet: Sheet): Open {
        val name = "DroidDeck ${sheet.title} $stamp.csv"
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, "text/csv")
            put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/DroidDeck")
        }
        val uri = ctx.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: throw AgentError("Could not create $name in Downloads.")
        // The byte-order mark makes Excel read the file as UTF-8.
        ctx.contentResolver.openOutputStream(uri, "w")?.use {
            it.write(("﻿" + sheet.columns.joinToString(",") { (_, h) -> cell(h) } + "\n").toByteArray(Charsets.UTF_8))
        } ?: throw AgentError("Could not write $name.")
        return Open(uri, name, 0)
    }

    private fun cell(v: Any?): String {
        val s = when (v) {
            null -> ""
            is Double -> if (v % 1.0 == 0.0) v.toLong().toString() else v.toString()
            else -> v.toString()
        }.replace("\r", " ").replace("\n", " ").trim()
        return if (s.any { it == ',' || it == '"' }) "\"" + s.replace("\"", "\"\"") + "\"" else s
    }
}
