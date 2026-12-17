// Actual free reading progress, separate from the 100 read-request profile.
import http from 'k6/http';
import {sleep, check} from 'k6';
import execution from 'k6/execution';
import { Counter } from 'k6/metrics';
const origin = 'http://127.0.0.1:3089';
const endpoint = origin + '/api/v1/me/progress/free';
const seconds = Number(__ENV.TOR_FLOW_SCALE_SECONDS || '30');
if (![30,60,180,1800].includes(seconds)) throw new Error('disposable FLOW settings only');
export const options = {
  noCookiesReset: true,
  scenarios: {progress: {executor:'per-vu-iterations', vus:2, iterations:seconds, maxDuration:(seconds+30)+'s'}},
  thresholds: {checks:['rate==1']},
};
function value(response, name) {
  const values = response.cookies[name];
  if (!values || values.length !== 1) throw new Error('disposable fixture cookie missing');
  return values[0].value;
}
export function setup() {
  const users=[];
  for(let i=0;i<2;i++){
    const jar=new http.CookieJar();
    const page=http.get(origin+'/register',{jar});
    const csrf=String(page.body || '').match(/name="csrf_token" value="([^"]+)"/)?.[1];
    if(page.status!==200||!csrf)throw new Error('registration form missing');
    const before=value(page,'tor-dev-csrf');
    const reply=http.post(origin+'/register',{
      email:'flow-scale-reader-'+i+'@example.invalid',display_name:'Disposal Reader '+i,
      password:'LocalFlowOnlyBuild2026',csrf_token:csrf
    },{jar,headers:{Origin:origin},redirects:0});
    if(reply.status!==303)throw new Error('fixture registration refused: '+reply.status);
    users.push({session:value(reply,'tor-dev-session'),csrfCookie:before,csrf});
  }
  return {users};
}
const statusKeys=['401','403','409','429','500','502','503','504','5xx','transport','other'];
const failureCounts=Object.fromEntries(['read','write'].flatMap(operation=>
  statusKeys.map(status=>[operation+'_'+status,new Counter('flow_progress_failure_'+operation+'_'+status)])));
function failure(operation,response){
  const {status,timings}=response;
  const key=statusKeys.includes(String(status))?String(status):status>=500?'5xx':!status?'transport':'other';
  failureCounts[operation+'_'+key].add(1);
  // Numeric-only failure evidence for the isolated runner. Never print headers, cookies or payloads.
  const ms=value=>Number.isFinite(value)?Math.round(value):null;
  console.warn(JSON.stringify({kind:'FLOW_SCALE_PROGRESS_FAILURE',atMs:Date.now(),operation,status,
    lane:execution.vu.idInTest,iteration:execution.scenario.iterationInTest,
    durationMs:ms(timings?.duration),waitingMs:ms(timings?.waiting)}));
}
const skippedWrites = new Counter('flow_progress_skipped_write_after_read_failure');
const pace = before => sleep(Math.max(0,1000-(Date.now()-before))/1000);
let jar;
export default function(data){
  const before=Date.now();
  const user=data.users[execution.vu.idInTest-1];
  if(!user)throw new Error('reader lane missing');
  if(!jar){
    jar=new http.CookieJar();
    jar.set(origin,'tor-dev-session',user.session,{path:'/'});
    jar.set(origin,'tor-dev-csrf',user.csrfCookie,{path:'/'});
  }
  const headers={Origin:origin};
  const get=http.get(endpoint+'?chapter_id=401',{jar,headers,tags:{name:'progress_current'}});
  if(!check(get,{'progress can be read':r=>r.status===200})){
    failure('read',get);
    skippedWrites.add(1);
    pace(before);
    return;
  }
  const previous=get.json(),next=Number(previous.revision)+1;
  const put=http.put(endpoint,JSON.stringify({chapter_id:'401',version_id:'501',block_id:1,
    char_offset:next,expected_revision:previous.revision}),
    {jar,headers:{...headers,'x-csrf-token':user.csrf,'Content-Type':'application/json'},
      tags:{name:'forward_progress_write'}});
  if(!check(put,{'new offset committed once':r=>r.status===200&&Number(r.json().revision)===next})){
    failure('write',put);
  }
  pace(before);
}
