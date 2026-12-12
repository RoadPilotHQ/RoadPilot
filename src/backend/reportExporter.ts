import { invoke, isTauri } from '@tauri-apps/api/core'

/** Name shared with `src-tauri/src/validation_export.rs`. */
export const SAVE_REPORT_COMMAND = 'save_validation_report'

export interface ReportExporter {
  /** Whether files can be written without the user doing anything (the desktop app). */
  readonly automatic: boolean
  /** Saves one new file and resolves to where it is. */
  save(name: string, contents: string): Promise<string>
}

const desktop: ReportExporter = {
  automatic: true,
  save: (name, contents) => invoke<string>(SAVE_REPORT_COMMAND, { name, contents }),
}

/** In a plain browser the file is offered as a download. */
const browser: ReportExporter = {
  automatic: false,
  async save(name, contents) {
    const url = URL.createObjectURL(new Blob([contents], { type: 'text/plain' }))
    const link = document.createElement('a')
    link.href = url
    link.download = name
    link.click()
    URL.revokeObjectURL(url)
    return name
  },
}

export function createDefaultReportExporter(): ReportExporter {
  return isTauri() ? desktop : browser
}
