package wezterm.companion.service

import androidx.core.net.toUri
import wezterm.companion.core.PaneSummary

/**
 * A tab as WezTerm's tab bar numbers it: from 1 in each window. [window]
 * is set only when the computer has more than one window.
 */
data class TabNumber(val window: Int?, val tab: Int) {
    override fun toString(): String =
        listOfNotNull(window?.let { "Window $it" }, "Tab $tab").joinToString(" · ")
}

/** The panes grouped by tab, in WezTerm's tab bar order */
fun List<PaneSummary>.tabs(): List<List<PaneSummary>> =
    groupBy { it.tabId }.values
        .sortedBy { it.first().tabIndex }
        .map { tab -> tab.sortedBy { it.paneIndex } }

/** Numbers each tab the way WezTerm's tab bar does */
fun List<PaneSummary>.tabNumbers(): Map<ULong, TabNumber> {
    val tabs = tabs()
    val windows = tabs.map { it.first().windowId }.distinct()
    val perWindow = mutableMapOf<ULong, Int>()
    return tabs.associate { tab ->
        val first = tab.first()
        val number = perWindow.merge(first.windowId, 1, Int::plus)!!
        first.tabId to TabNumber(
            window = if (windows.size > 1) windows.indexOf(first.windowId) + 1 else null,
            tab = number,
        )
    }
}

/**
 * Says where a pane is, e.g. "stefan_agent · Tab 1 · left": enough to
 * recognize it from a notification without opening the app. The folder
 * comes first as it is the most recognizable. Null if the pane is not in
 * this list.
 */
fun List<PaneSummary>.locationOf(paneId: ULong): String? {
    val pane = find { it.paneId == paneId } ?: return null
    return listOfNotNull(
        pane.workingDir?.let(::folderName),
        tabNumbers()[pane.tabId]?.toString(),
        pane.position.takeIf { it.isNotBlank() },
    ).joinToString(" · ")
}

/** `file://host/home/me/dev/project/` -> `project`; the home folder is `~` */
fun folderName(url: String): String? {
    val segments = url.toUri().pathSegments
    return when {
        segments.isEmpty() -> null
        segments.size == 2 && segments[0] in setOf("home", "Users") -> "~"
        else -> segments.last()
    }
}
