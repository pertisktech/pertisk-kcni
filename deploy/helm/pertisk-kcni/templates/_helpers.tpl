{{- define "pertisk-kcni.name" -}}
pertisk-kcni
{{- end -}}

{{- define "pertisk-kcni.fullname" -}}
pertisk-kcni
{{- end -}}

{{- define "pertisk-kcni.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
{{- default (include "pertisk-kcni.fullname" .) .Values.serviceAccount.name -}}
{{- else -}}
{{- default "default" .Values.serviceAccount.name -}}
{{- end -}}
{{- end -}}

{{- define "pertisk-kcni.image" -}}
{{- $tag := .Values.image.tag | default .Chart.AppVersion -}}
{{- printf "%s:%s" .Values.image.repository $tag -}}
{{- end -}}

{{- define "pertisk-kcni.relayName" -}}
pertisk-relay
{{- end -}}

{{- define "pertisk-kcni.relaySelector" -}}
app.kubernetes.io/name: {{ include "pertisk-kcni.relayName" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}

{{- define "pertisk-kcni.relayLabels" -}}
{{ include "pertisk-kcni.relaySelector" . }}
app.kubernetes.io/part-of: pertisk-kcni
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end -}}

{{- define "pertisk-kcni.labels" -}}
app.kubernetes.io/name: {{ include "pertisk-kcni.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end -}}
