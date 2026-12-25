// What each activity-log action is called on screen. The service uses the
// same names, for searching the history and exporting it.
import names from '../../../../crates/nexus-common/actions.json'

export const ACTIONS: Record<string, string> = names
