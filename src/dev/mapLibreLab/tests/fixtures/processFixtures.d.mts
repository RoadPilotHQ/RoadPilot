/** Types of `processFixtures.mjs` (B1.5.4B process tests). */
export declare const FAKE_SERVER: string
export declare const CWD: string
export declare const IS_WINDOWS: boolean
export declare function spawnUnrelatedNode(): number
export declare function endTestOwnedProcess(pid: number): void
export declare function testPort(): Promise<number>
