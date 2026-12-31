export function langsmith(project, send = fetch) {
  const key = process.env.LANGSMITH_API_KEY
  if (!key) throw Error('LANGSMITH_API_KEY required for --upload')
  const base = process.env.LANGSMITH_ENDPOINT || 'https://api.smith.langchain.com'
  if (!/^https:\/\/(?:[a-z0-9-]+\.)?api\.smith\.langchain\.com$/.test(base))
    throw Error('Unsupported LangSmith endpoint')
  return async (method, path, body) => {
    const headers = { 'x-api-key': key, 'content-type': 'application/json' }
    if (process.env.LANGSMITH_WORKSPACE_ID) headers['x-tenant-id'] = process.env.LANGSMITH_WORKSPACE_ID
    const response = await send(base + path, {
      method,
      headers,
      redirect: 'error',
      signal: AbortSignal.timeout(20000),
      body: body
        ? JSON.stringify({ ...body, session_name: project })
            .replaceAll(key, '[redacted]')
            .replaceAll(process.env.OPENAI_API_KEY || '\u0000', '[redacted]')
        : undefined,
    })
    if (!response.ok) throw Error('LangSmith ' + method + ' ' + path + ' returned HTTP ' + response.status)
    if (method === 'GET') return response.json()
    await response.arrayBuffer()
  }
}
