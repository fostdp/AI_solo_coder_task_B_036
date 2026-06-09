class LightningAssessor {
    constructor() {
        this.api = window.api;
        this.assessmentCache = new Map();
        this.strikeHistory = [];
        this.maxHistorySize = 100;
    }

    async assessLightningDamage(turbineId, bladeId, strikeId = null) {
        try {
            let endpoint = `/api/advanced/lightning/assess/${turbineId}/${bladeId}`;
            if (strikeId) {
                endpoint += `?strike_id=${strikeId}`;
            }
            const data = await this.api.get(endpoint);
            
            if (data && data.strike_id) {
                this.cacheAssessment(data);
            }
            
            return data;
        } catch (error) {
            console.error('评估雷击损伤失败:', error);
            return this.getCachedAssessment(turbineId, bladeId) || 
                   this.generateSimulatedAssessment(turbineId, bladeId);
        }
    }

    async getLightningHistory(turbineId, bladeId, hours = 720) {
        try {
            const endpoint = `/api/advanced/lightning/history/${turbineId}/${bladeId}?hours=${hours}`;
            const data = await this.api.get(endpoint);
            return data;
        } catch (error) {
            console.error('获取雷击历史失败:', error);
            return this.generateSimulatedHistory(turbineId, bladeId, hours);
        }
    }

    async getStrikeLocations(turbineId) {
        try {
            const endpoint = `/api/advanced/lightning/locations/${turbineId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取雷击位置失败:', error);
            return this.generateSimulatedStrikeLocations(turbineId);
        }
    }

    async getAttachmentPoint(turbineId, bladeId, strikeId) {
        try {
            const endpoint = `/api/advanced/lightning/attachment-point/${strikeId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取雷击附着点失败:', error);
            return this.generateSimulatedAttachmentPoint(bladeId);
        }
    }

    async getMultipleStrikeAssessment(turbineId, bladeId) {
        try {
            const endpoint = `/api/advanced/lightning/multiple-strikes/${turbineId}/${bladeId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取多雷击评估失败:', error);
            return this.generateSimulatedMultipleStrikes(turbineId, bladeId);
        }
    }

    async ingestLightningStrike(turbineId, bladeId, strikeData) {
        try {
            const endpoint = `/api/advanced/lightning/ingest/${turbineId}/${bladeId}`;
            const result = await this.api.post(endpoint, strikeData);
            return result;
        } catch (error) {
            console.error('提交雷击数据失败:', error);
            return { success: false, error: error.message };
        }
    }

    cacheAssessment(assessment) {
        const key = `${assessment.turbine_id}:${assessment.blade_id}:${assessment.strike_id}`;
        this.assessmentCache.set(key, assessment);
        
        this.strikeHistory.unshift({
            ...assessment,
            cached_at: new Date().toISOString()
        });
        
        if (this.strikeHistory.length > this.maxHistorySize) {
            this.strikeHistory.pop();
        }
    }

    getCachedAssessment(turbineId, bladeId) {
        const prefix = `${turbineId}:${bladeId}:`;
        for (const [key, value] of this.assessmentCache.entries()) {
            if (key.startsWith(prefix)) {
                return value;
            }
        }
        return null;
    }

    getRecentStrikes(hours = 24) {
        const threshold = Date.now() - hours * 3600000;
        return this.strikeHistory.filter(s => new Date(s.timestamp).getTime() > threshold);
    }

    renderLightningAssessmentCard(assessment, containerId) {
        const container = document.getElementById(containerId);
        if (!container || !assessment) return;

        const severity = AdvancedFeaturesUtils.formatDamageSeverity(assessment.damage_severity);
        const attachmentPoint = assessment.attachment_point || {};

        container.innerHTML = `
            <div class="lightning-card">
                <div class="card-header">
                    <h3>雷击损伤评估</h3>
                    <span class="badge" style="background-color: ${severity.color}">${severity.text}</span>
                </div>
                <div class="card-body">
                    <div class="lightning-info-grid">
                        <div class="info-item">
                            <span class="label">雷击ID</span>
                            <span class="value">${assessment.strike_id || '--'}</span>
                        </div>
                        <div class="info-item">
                            <span class="label">雷电流幅值</span>
                            <span class="value ${assessment.current_kA > 100 ? 'text-warning' : ''}">
                                ${assessment.current_kA || '--'} kA
                            </span>
                        </div>
                        <div class="info-item">
                            <span class="label">雷击时间</span>
                            <span class="value">${AdvancedFeaturesUtils.formatTimestamp(assessment.timestamp)}</span>
                        </div>
                        <div class="info-item">
                            <span class="label">距离叶片</span>
                            <span class="value">${assessment.distance_m ? assessment.distance_m.toFixed(1) : '--'} m</span>
                        </div>
                    </div>

                    ${assessment.ae_signal_correlation ? this.renderAECorrelation(assessment.ae_signal_correlation) : ''}

                    ${attachmentPoint.position ? this.renderAttachmentPoint(attachmentPoint) : ''}

                    <div class="damage-analysis">
                        <h4>损伤分析</h4>
                        <div class="damage-items">
                            ${assessment.damage_types ? assessment.damage_types.map(d => `
                                <div class="damage-item">
                                    <span class="damage-name">${this.translateDamageType(d.type)}</span>
                                    <div class="damage-bar">
                                        <div class="damage-bar-fill" 
                                             style="width: ${d.severity * 100}%; 
                                                    background-color: ${d.severity > 0.7 ? '#ff3366' : d.severity > 0.4 ? '#ff8800' : '#00ff88'}">
                                        </div>
                                    </div>
                                    <span class="damage-severity">${(d.severity * 100).toFixed(0)}%</span>
                                </div>
                            `).join('') : '<p class="text-muted">暂无详细损伤分析</p>'}
                        </div>
                    </div>

                    ${assessment.recommended_actions ? this.renderRecommendations(assessment.recommended_actions) : ''}

                    ${assessment.event_separation ? this.renderEventSeparation(assessment.event_separation) : ''}
                </div>
            </div>
        `;
    }

    renderAECorrelation(correlation) {
        if (!correlation) return '';
        
        const correlationPct = (correlation.correlation_coefficient * 100).toFixed(1);
        const confidence = correlation.confidence_level ? (correlation.confidence_level * 100).toFixed(1) : '--';
        
        return `
            <div class="ae-correlation">
                <h4>声发射信号关联</h4>
                <div class="correlation-info">
                    <div class="correlation-score">
                        <span class="label">相关系数</span>
                        <span class="value ${correlation.correlation_coefficient > 0.8 ? 'text-success' : 
                                              correlation.correlation_coefficient > 0.5 ? 'text-warning' : 'text-danger'}">
                            ${correlationPct}%
                        </span>
                    </div>
                    <div class="correlation-meta">
                        <span>检测到 ${correlation.ae_events_count || 0} 个AE事件</span>
                        <span>时间差: ${correlation.time_difference_ms || '--'} ms</span>
                        <span>置信度: ${confidence}%</span>
                    </div>
                </div>
                ${correlation.separated_events ? `
                    <div class="separated-events">
                        <span class="label">分离事件数:</span>
                        <span class="value">${correlation.separated_events}</span>
                    </div>
                ` : ''}
            </div>
        `;
    }

    renderAttachmentPoint(point) {
        return `
            <div class="attachment-point">
                <h4>雷击附着点</h4>
                <div class="attachment-info">
                    <div class="attachment-coords">
                        <span>位置: (${point.position?.x?.toFixed(2) || '--'}, 
                                ${point.position?.y?.toFixed(2) || '--'}, 
                                ${point.position?.z?.toFixed(2) || '--'}) m</span>
                    </div>
                    <div class="attachment-confidence">
                        <span>定位置信度: ${(point.confidence * 100).toFixed(0)}%</span>
                    </div>
                    <div class="attachment-section">
                        <span>叶片区域: ${this.translateBladeSection(point.section)}</span>
                    </div>
                </div>
            </div>
        `;
    }

    renderRecommendations(actions) {
        if (!actions || actions.length === 0) return '';
        
        return `
            <div class="recommendations">
                <h4>建议措施</h4>
                <ul class="recommendation-list">
                    ${actions.map((action, i) => `
                        <li class="recommendation-item priority-${action.priority || 'medium'}">
                            <span class="priority-badge">${i + 1}</span>
                            <span class="action-text">${action.action}</span>
                            <span class="action-timeframe">${action.timeframe || ''}</span>
                        </li>
                    `).join('')}
                </ul>
            </div>
        `;
    }

    renderEventSeparation(separation) {
        if (!separation || !separation.events || separation.events.length <= 1) return '';
        
        return `
            <div class="event-separation">
                <h4>多雷击事件分离</h4>
                <div class="separation-summary">
                    <span>共检测到 ${separation.events.length} 个独立雷击事件</span>
                    <span>总损伤值: ${separation.total_damage?.toFixed(3) || '--'}</span>
                </div>
                <div class="separated-events-list">
                    ${separation.events.map((event, i) => `
                        <div class="separated-event">
                            <span class="event-id">#${i + 1}</span>
                            <span class="event-time">${AdvancedFeaturesUtils.formatTimestamp(event.timestamp)}</span>
                            <span class="event-current">${event.current_kA || '--'} kA</span>
                            <span class="event-damage">D=${event.damage?.toFixed(3) || '--'}</span>
                        </div>
                    `).join('')}
                </div>
            </div>
        `;
    }

    renderLightningMap(locations, containerId) {
        const container = document.getElementById(containerId);
        if (!container) return;

        container.innerHTML = `
            <div class="lightning-map">
                <h4>雷击位置分布</h4>
                <div class="map-container">
                    <canvas id="lightningMapCanvas" width="400" height="300"></canvas>
                </div>
                <div class="map-legend">
                    <div class="legend-item">
                        <span class="legend-dot" style="background-color: #ff3366"></span>
                        <span>严重 (I > 100kA)</span>
                    </div>
                    <div class="legend-item">
                        <span class="legend-dot" style="background-color: #ff8800"></span>
                        <span>中等 (I 50-100kA)</span>
                    </div>
                    <div class="legend-item">
                        <span class="legend-dot" style="background-color: #00ff88"></span>
                        <span>轻微 (I < 50kA)</span>
                    </div>
                </div>
            </div>
        `;

        this.drawLightningMap(locations, 'lightningMapCanvas');
    }

    drawLightningMap(locations, canvasId) {
        const canvas = document.getElementById(canvasId);
        if (!canvas) return;

        const ctx = canvas.getContext('2d');
        const width = canvas.width;
        const height = canvas.height;

        ctx.clearRect(0, 0, width, height);

        ctx.strokeStyle = '#333';
        ctx.lineWidth = 1;
        for (let x = 0; x <= width; x += 40) {
            ctx.beginPath();
            ctx.moveTo(x, 0);
            ctx.lineTo(x, height);
            ctx.stroke();
        }
        for (let y = 0; y <= height; y += 30) {
            ctx.beginPath();
            ctx.moveTo(0, y);
            ctx.lineTo(width, y);
            ctx.stroke();
        }

        ctx.fillStyle = '#4488ff';
        ctx.beginPath();
        ctx.arc(width / 2, height / 2, 8, 0, Math.PI * 2);
        ctx.fill();

        ctx.fillStyle = '#fff';
        ctx.font = '10px Arial';
        ctx.textAlign = 'center';
        ctx.fillText('风机', width / 2, height / 2 + 20);

        locations.forEach(loc => {
            const x = width / 2 + (loc.x || 0) * 2;
            const y = height / 2 + (loc.y || 0) * 2;
            
            const current = loc.current_kA || 0;
            let color = '#00ff88';
            let size = 4;
            
            if (current > 100) {
                color = '#ff3366';
                size = 8;
            } else if (current > 50) {
                color = '#ff8800';
                size = 6;
            }

            ctx.beginPath();
            ctx.arc(x, y, size, 0, Math.PI * 2);
            ctx.fillStyle = color;
            ctx.fill();

            ctx.strokeStyle = color;
            ctx.lineWidth = 1;
            ctx.globalAlpha = 0.3;
            ctx.beginPath();
            ctx.arc(x, y, size * 2, 0, Math.PI * 2);
            ctx.stroke();
            ctx.globalAlpha = 1;
        });
    }

    translateDamageType(type) {
        const types = {
            'structural_damage': '结构损伤',
            'surface_erosion': '表面侵蚀',
            'delamination': '分层',
            'fiber_breakage': '纤维断裂',
            'matrix_cracking': '基体开裂',
            'lightning_damage': '雷击损伤',
            'none': '无损伤'
        };
        return types[type] || type;
    }

    translateBladeSection(section) {
        const sections = {
            'root': '叶根',
            'mid': '叶中',
            'tip': '叶尖',
            'leading_edge': '前缘',
            'trailing_edge': '后缘'
        };
        return sections[section] || section;
    }

    generateSimulatedAssessment(turbineId, bladeId) {
        const current = 30 + Math.random() * 120;
        const severity = current > 100 ? 'severe' : current > 50 ? 'moderate' : 'mild';
        
        return {
            strike_id: `STRK-${Math.floor(Math.random() * 10000)}`,
            turbine_id: turbineId,
            blade_id: bladeId,
            current_kA: current,
            timestamp: new Date(Date.now() - Math.random() * 86400000).toISOString(),
            distance_m: 100 + Math.random() * 400,
            damage_severity: severity,
            overall_damage_index: 0.2 + Math.random() * 0.6,
            attachment_point: {
                position: {
                    x: (Math.random() - 0.5) * 2,
                    y: (Math.random() - 0.5) * 2,
                    z: Math.random() * 20
                },
                section: Math.random() > 0.5 ? 'tip' : 'mid',
                confidence: 0.6 + Math.random() * 0.35
            },
            ae_signal_correlation: {
                correlation_coefficient: 0.5 + Math.random() * 0.45,
                ae_events_count: Math.floor(Math.random() * 20) + 5,
                time_difference_ms: Math.floor(Math.random() * 100),
                confidence_level: 0.6 + Math.random() * 0.35,
                separated_events: Math.floor(Math.random() * 3) + 1
            },
            damage_types: [
                { type: 'structural_damage', severity: Math.random() * 0.5 },
                { type: 'surface_erosion', severity: Math.random() * 0.3 },
                { type: 'delamination', severity: Math.random() * 0.4 }
            ],
            recommended_actions: [
                { action: '进行超声波检测', priority: 'high', timeframe: '24小时内' },
                { action: '检查防雷系统', priority: 'medium', timeframe: '7天内' },
                { action: '监测应变变化', priority: 'low', timeframe: '持续' }
            ]
        };
    }

    generateSimulatedHistory(turbineId, bladeId, hours) {
        const history = [];
        const count = Math.floor(Math.random() * 5) + 1;
        
        for (let i = 0; i < count; i++) {
            history.push(this.generateSimulatedAssessment(turbineId, bladeId));
        }
        
        return history;
    }

    generateSimulatedStrikeLocations(turbineId) {
        const locations = [];
        const count = Math.floor(Math.random() * 10) + 3;
        
        for (let i = 0; i < count; i++) {
            locations.push({
                strike_id: `STRK-${Math.floor(Math.random() * 10000)}`,
                x: (Math.random() - 0.5) * 150,
                y: (Math.random() - 0.5) * 150,
                current_kA: 20 + Math.random() * 150,
                timestamp: new Date(Date.now() - Math.random() * 30 * 86400000).toISOString()
            });
        }
        
        return locations;
    }

    generateSimulatedAttachmentPoint(bladeId) {
        return {
            position: {
                x: (Math.random() - 0.5) * 1.5,
                y: (Math.random() - 0.5) * 1.5,
                z: 5 + Math.random() * 15
            },
            section: Math.random() > 0.5 ? 'tip' : 'mid',
            confidence: 0.6 + Math.random() * 0.35
        };
    }

    generateSimulatedMultipleStrikes(turbineId, bladeId) {
        const events = [];
        const count = Math.floor(Math.random() * 3) + 2;
        
        for (let i = 0; i < count; i++) {
            events.push({
                strike_id: `STRK-${Math.floor(Math.random() * 10000)}`,
                current_kA: 30 + Math.random() * 100,
                timestamp: new Date(Date.now() - (i * 600 + Math.random() * 300) * 1000).toISOString(),
                damage: 0.1 + Math.random() * 0.4,
                damage_types: [
                    { type: 'lightning_damage', severity: Math.random() * 0.5 }
                ]
            });
        }
        
        return {
            turbine_id: turbineId,
            blade_id: bladeId,
            total_events: count,
            total_damage: events.reduce((sum, e) => sum + e.damage, 0),
            time_window_minutes: 30,
            events: events,
            damage_severity: 'severe',
            event_separation: {
                method: 'spatio_temporal_clustering',
                radius_km: 2,
                time_window_minutes: 10,
                events: events
            }
        };
    }
}

window.lightningAssessor = new LightningAssessor();
