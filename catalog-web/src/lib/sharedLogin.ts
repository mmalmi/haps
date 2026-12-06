import {
  applySharedLoginFlag,
  createSharedLoginClient,
  DEFAULT_SHARED_LOGIN_ORIGIN,
  getSharedLoginBackupUrl,
  isSharedLoginEnabled as isSharedLoginEnabledCore,
  isSharedLoginUnavailableError,
  readSharedLoginSelection,
  writeSharedLoginSelection,
  type SharedLoginAccount,
  type SharedLoginClient,
  type SharedLoginSelection,
  type SharedLoginStorage,
} from '@iris/identity/sharedLogin'

export {
  getSharedLoginBackupUrl,
  isSharedLoginUnavailableError,
  readSharedLoginSelection,
  writeSharedLoginSelection,
  type SharedLoginAccount,
  type SharedLoginSelection,
}

let client: SharedLoginClient | null = null
let userSelectionEpoch = 0

function readConfiguredSharedLoginOrigin(): string | undefined {
  const configured = (import.meta.env as Record<string, unknown> | undefined)?.VITE_IRIS_LOGIN_ORIGIN
  return typeof configured === 'string' && configured.trim().length > 0 ? configured.trim() : undefined
}

function hasConfiguredSharedLoginOrigin(): boolean {
  return readConfiguredSharedLoginOrigin() !== undefined
}

export function getSharedLoginOrigin(): string {
  return readConfiguredSharedLoginOrigin() ?? DEFAULT_SHARED_LOGIN_ORIGIN
}

export function isSharedLoginEnabled(storage?: SharedLoginStorage | null): boolean {
  return isSharedLoginEnabledCore(storage, {
    defaultEnabled: hasConfiguredSharedLoginOrigin() ? true : undefined,
  })
}

export function initSharedLoginFlag(): boolean {
  const result = applySharedLoginFlag({
    defaultEnabled: hasConfiguredSharedLoginOrigin() ? true : undefined,
  })
  if (!result.enabled) {
    destroySharedLoginClient()
  }
  return result.enabled
}

export function bumpSharedLoginUserEpoch(): number {
  userSelectionEpoch += 1
  return userSelectionEpoch
}

export function getSharedLoginUserEpoch(): number {
  return userSelectionEpoch
}

export function getSharedLoginClient(): SharedLoginClient {
  if (!isSharedLoginEnabled()) {
    throw new Error('Shared login is disabled.')
  }
  if (!client) {
    client = createSharedLoginClient({
      origin: getSharedLoginOrigin(),
    })
  }
  return client
}

export function destroySharedLoginClient(): void {
  if (client) {
    client.destroy()
    client = null
  }
}
