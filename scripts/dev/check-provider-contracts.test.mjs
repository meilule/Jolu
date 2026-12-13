import test from 'node:test'
import assert from 'node:assert/strict'
import { rustParameters, compareParameters } from './check-provider-contracts.mjs'
test('command parser handles injected state, generic commas, options and digit names', () => {
  const params = rustParameters("#[tauri::command] pub async fn update(app: tauri::AppHandle, db: State<'_, Db>, context_1m: Option<bool>, id: String, map: Vec<(String, String)>) {}", 'update')
  assert.deepEqual(params.map(item => [item.name,item.optional]), [['context1m',true],['id',false],['map',false]])
})
test('command contract rejects unknown, missing, nullable required and wrong types', () => {
  const rust = [{name:'id',optional:false,type:'String'}]
  assert.equal(compareParameters('test',[{name:'id',optional:false,nullable:false,primitive:'string'}],rust).length,0)
  assert.ok(compareParameters('test',[],rust).length)
  assert.ok(compareParameters('test',[{name:'wrong'}],rust).length)
  assert.ok(compareParameters('test',[{name:'id',nullable:true}],rust).length)
  assert.ok(compareParameters('test',[{name:'id',primitive:'number'}],rust).length)
})

test("provider transport rejects aliased and direct untyped invoke calls", async () => {
  const {hasUntypedProviderTransport} = await import('./check-provider-contracts.mjs')
  assert.equal(hasUntypedProviderTransport('import {invoke as send} from "@/lib/api"; send("list_connections")'), true)
  assert.equal(hasUntypedProviderTransport('import * as api from "@/lib/api"; api.invoke("list_connections")'), true)
  assert.equal(hasUntypedProviderTransport('import * as api from "@/lib/api"; api["invoke"]("list_connections")'), true)
  assert.equal(hasUntypedProviderTransport('import * as transport from "./transport.ts"; transport.invoke("list_connections")'), true)
  assert.equal(hasUntypedProviderTransport('import {invokeCommand} from "./invokeCommand.ts"; invokeCommand("list_connections")'), false)
  assert.equal(hasUntypedProviderTransport("// invoke(\"fake\")\n const text = 'invoke(\"fake\")'"), false)
})
